//! Imported OpenStreetMap catalog (port of apps/api/src/modules/restaurants/catalog.ts, with chains and
//! accent-insensitive trigram search from migration 010).

use safeeat_contracts::{
    ChainRef, Evidence, EvidenceKind, GlutenSupport, Restaurant, RestaurantSuggestion,
    SuggestionKind, SupportSource,
};

use crate::error::ApiResult;
use crate::providers::openstreetmap::is_broad_query;
use crate::state::AppState;
use crate::util::sql_iso;

#[derive(sqlx::FromRow, Clone)]
pub struct CatalogRow {
    pub id: String,
    pub name: String,
    pub address: String,
    pub latitude: f64,
    pub longitude: f64,
    pub website: Option<String>,
    pub phone: Option<String>,
    /// "kind url" of each page that says it has gluten-free options, comments first.
    pub web: Vec<String>,
    pub chain_key: Option<String>,
    pub chain_name: Option<String>,
    pub imported_at: String,
    pub distance_m: Option<f64>,
    pub category: String,
    pub cuisine: Option<String>,
    pub photo: Option<String>,
}

/// `$2,$3` are longitude, latitude.
pub const POINT: &str = "ST_SetSRID(ST_MakePoint($2,$3),4326)::geography";

pub fn fields(nearby: bool) -> String {
    format!(
        "id,name,address,ST_Y(location::geometry) AS latitude,ST_X(location::geometry) AS longitude,website,phone,ARRAY(SELECT w.kind||' '||w.url FROM restaurant_web_sources w WHERE w.restaurant_id=restaurant_catalog.id ORDER BY w.kind,w.url) AS web,chain_key,chain_name,{} AS imported_at,{} AS distance_m,category,cuisine,photo",
        sql_iso("imported_at"),
        if nearby { format!("ST_Distance(location,{POINT})") } else { "NULL::float8".into() }
    )
}

/// The pages behind a place, each with its link. None is an inspection.
fn web_evidence(web: &[String]) -> Vec<Evidence> {
    web.iter()
        .filter_map(|source| source.split_once(' '))
        .map(|(kind, url)| {
            let host = url::Url::parse(url)
                .ok()
                .and_then(|u| {
                    u.host_str()
                        .map(|h| h.trim_start_matches("www.").to_string())
                })
                .unwrap_or_default();
            Evidence {
                text: if kind == "comments" {
                    format!("Recomendado para comer sin gluten en {host}.")
                } else {
                    format!("La web del local ({host}) menciona opciones sin gluten.")
                },
                source: host,
                kind: EvidenceKind::Uncertainty,
                url: Some(url.to_string()),
            }
        })
        .collect()
}

pub fn restaurant(row: CatalogRow) -> Restaurant {
    let from_web = row.id.starts_with("web_");
    let mut parts = row.id.splitn(3, '_').skip(1);
    let kind = match parts.next() {
        Some("w") => "way",
        Some("r") => "relation",
        _ => "node",
    };
    let osm_id = parts.next().unwrap_or_default().to_string();
    let comments = row.web.iter().any(|w| w.starts_with("comments "));
    let (support, support_source) = match (row.web.is_empty(), comments) {
        (true, _) => (GlutenSupport::Unknown, SupportSource::Insufficient),
        (_, true) => (GlutenSupport::GlutenFreeOptions, SupportSource::Comments),
        _ => (GlutenSupport::GlutenFreeOptions, SupportSource::Website),
    };
    let evidence = if row.web.is_empty() {
        vec![Evidence {
            source: "SafeEat".into(),
            kind: EvidenceKind::Uncertainty,
            text: "Aún no hay información sobre opciones sin gluten.".into(),
            url: None,
        }]
    } else {
        web_evidence(&row.web)
    };
    Restaurant {
        chain: row.chain_key.clone().map(|key| ChainRef {
            key,
            name: row
                .chain_name
                .clone()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| row.name.clone()),
        }),
        id: row.id,
        name: row.name,
        address: row.address,
        latitude: Some(row.latitude),
        longitude: Some(row.longitude),
        website: row.website.filter(|v| !v.is_empty()),
        phone: row.phone.filter(|v| !v.is_empty()),
        maps_url: if from_web {
            format!(
                "https://www.openstreetmap.org/?mlat={0}&mlon={1}#map=18/{0}/{1}",
                row.latitude, row.longitude
            )
        } else {
            format!("https://www.openstreetmap.org/{kind}/{osm_id}")
        },
        gluten_support: support,
        support_source: Some(support_source),
        comments,
        community_created: None,
        review_group: None,
        rating: None,
        gluten_reports: None,
        evidence,
        source: if from_web {
            "Página enlazada · CartoCiudad (IGN)".into()
        } else {
            "OpenStreetMap · ODbL".into()
        },
        attributions: vec![if from_web {
            "Posición: CartoCiudad, CC BY 4.0 ign.es".into()
        } else {
            "© OpenStreetMap contributors".into()
        }],
        fetched_at: row.imported_at,
        distance_m: row.distance_m.map(|d| d.round()),
        has_local_review: None,
        category: Some(row.category).filter(|c| !c.is_empty()),
        cuisine: row.cuisine.filter(|c| !c.is_empty()),
        photo: row.photo.as_deref().and_then(super::details::photo),
    }
}

pub async fn ready(state: &AppState) -> ApiResult<bool> {
    Ok(
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM restaurant_catalog_imports)")
            .fetch_one(&state.db)
            .await?,
    )
}

/// Whether an imported region covers this point (migration 016: grid of cells with
/// data). Outside it the catalog has no data, which is not the same as no restaurants.
pub async fn covers(state: &AppState, latitude: f64, longitude: f64) -> ApiResult<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM restaurant_catalog_coverage WHERE ST_Intersects(cell,ST_SetSRID(ST_MakePoint($1,$2),4326)))",
    )
    .bind(longitude)
    .bind(latitude)
    .fetch_one(&state.db)
    .await?)
}

/// Share (0..=1) of a bounding box inside the imported regions.
pub async fn coverage(state: &AppState, bbox: (f64, f64, f64, f64)) -> ApiResult<f64> {
    let (west, south, east, north) = bbox;
    Ok(sqlx::query_scalar::<_, Option<f64>>(
        "WITH env AS (SELECT ST_MakeEnvelope($1,$2,$3,$4,4326) AS g)
         SELECT ST_Area(ST_Intersection(ST_Union(c.cell),env.g))/NULLIF(ST_Area(env.g),0)
         FROM restaurant_catalog_coverage c, env WHERE c.cell && env.g GROUP BY env.g",
    )
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .fetch_optional(&state.db)
    .await?
    .flatten()
    .unwrap_or(0.0)
    .clamp(0.0, 1.0))
}

/// Coverage at or above which a view counts as covered (the app notes the rest).
pub const COVERED_SHARE: f64 = 0.5;

pub async fn get(state: &AppState, id: &str) -> ApiResult<Option<Restaurant>> {
    Ok(sqlx::query_as::<_, CatalogRow>(&format!(
        "SELECT {} FROM restaurant_catalog WHERE id=$1",
        fields(false)
    ))
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .map(restaurant))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GlutenMode {
    Any,
    Options,
    Dedicated,
}

fn gluten_filter(mode: GlutenMode) -> String {
    // Lists that do not depend on the place, so PostgreSQL builds each one once instead of
    // reading the reports again for each of the 150,000 places.
    let reported = |supports: &str| {
        let list = |column: &str| {
            format!("(SELECT r.{column} FROM restaurant_gluten_reports r WHERE r.{column} IS NOT NULL AND r.revoked_at IS NULL AND r.support IN ({supports}) AND NOT r.felt_ill)")
        };
        let (places, chains) = (list("restaurant_id"), list("chain_key"));
        format!("(restaurant_catalog.id IN {places} OR restaurant_catalog.chain_key IN {chains} OR 'name:'||restaurant_catalog.search_name IN {chains})")
    };
    match mode {
        GlutenMode::Any => String::new(),
        // A page never makes a place "100 %": only someone who was there.
        GlutenMode::Dedicated => format!("AND {}", reported("'DEDICATED_GLUTEN_FREE'")),
        GlutenMode::Options => format!(
            "AND (restaurant_catalog.id IN (SELECT w.restaurant_id FROM restaurant_web_sources w) OR {})",
            reported("'DEDICATED_GLUTEN_FREE','GLUTEN_FREE_OPTIONS'")
        ),
    }
}

/// Branches of one chain, nearest first (within 50 km when a location is known; else anywhere).
pub async fn chain_branches(
    state: &AppState,
    chain_key: &str,
    location: Option<(f64, f64)>,
    mode: GlutenMode,
    limit: i64,
) -> ApiResult<Vec<Restaurant>> {
    let filter = gluten_filter(mode);
    let rows = match location {
        Some((lat, lng)) => {
            let near = sqlx::query_as::<_, CatalogRow>(&format!(
                "SELECT {} FROM restaurant_catalog WHERE chain_key=$1 AND ST_DWithin(location,{POINT},50000) {filter} ORDER BY location <-> {POINT} LIMIT $4",
                fields(true)
            ))
            .bind(chain_key)
            .bind(lng)
            .bind(lat)
            .bind(limit)
            .fetch_all(&state.db)
            .await?;
            if near.is_empty() {
                sqlx::query_as::<_, CatalogRow>(&format!(
                    "SELECT {} FROM restaurant_catalog WHERE chain_key=$1 {filter} ORDER BY location <-> {POINT} LIMIT $4",
                    fields(true)
                ))
                .bind(chain_key)
                .bind(lng)
                .bind(lat)
                .bind(limit)
                .fetch_all(&state.db)
                .await?
            } else {
                near
            }
        }
        None => {
            sqlx::query_as::<_, CatalogRow>(&format!(
                "SELECT {} FROM restaurant_catalog WHERE chain_key=$1 {filter} ORDER BY name,id LIMIT $2",
                fields(false)
            ))
            .bind(chain_key)
            .bind(limit)
            .fetch_all(&state.db)
            .await?
        }
    };
    Ok(rows.into_iter().map(restaurant).collect())
}

/// Name (or broad "restaurantes cerca") search over the catalog.
pub async fn search(
    state: &AppState,
    query: &str,
    key: &str,
    location: Option<(f64, f64)>,
    mode: GlutenMode,
) -> ApiResult<Vec<Restaurant>> {
    let broad = is_broad_query(query);
    if (broad && location.is_none()) || (!broad && key.is_empty()) {
        return Ok(vec![]);
    }
    let filter = gluten_filter(mode);
    // $1 = normalized key; $2,$3 = point; $4 = radius.
    let name = if broad {
        "AND $1::text IS NOT NULL".to_string()
    } else {
        "AND (search_name LIKE '%'||$1||'%' OR restaurant_brand_name(COALESCE(chain_name,'')) LIKE '%'||$1||'%')".to_string()
    };
    let rows = match location {
        Some((lat, lng)) => {
            let order = if broad { String::new() } else { "similarity(search_name,$1) DESC,".into() };
            sqlx::query_as::<_, CatalogRow>(&format!(
                "SELECT {} FROM restaurant_catalog WHERE ST_DWithin(location,{POINT},$4) {name} {filter} ORDER BY {order} location <-> {POINT} LIMIT 100",
                fields(true)
            ))
            .bind(key)
            .bind(lng)
            .bind(lat)
            .bind(if broad { 12000.0 } else { 25000.0 })
            .fetch_all(&state.db)
            .await?
        }
        None => {
            sqlx::query_as::<_, CatalogRow>(&format!(
                "SELECT {} FROM restaurant_catalog WHERE true {name} {filter} ORDER BY similarity(search_name,$1) DESC,name LIMIT 100",
                fields(false)
            ))
            .bind(key)
            .fetch_all(&state.db)
            .await?
        }
    };
    if rows.is_empty() && !broad && key.len() >= 5 {
        let rows = fuzzy(state, key, location, &filter, 100).await?;
        return Ok(rows.into_iter().map(restaurant).collect());
    }
    Ok(rows.into_iter().map(restaurant).collect())
}

/// Second try for names with a typo ("burguer", "telepiza"): trigram word similarity,
/// nearest first. Only runs when the exact substring search found nothing.
async fn fuzzy(
    state: &AppState,
    key: &str,
    location: Option<(f64, f64)>,
    filter: &str,
    limit: i64,
) -> ApiResult<Vec<CatalogRow>> {
    Ok(match location {
        Some((lat, lng)) => {
            sqlx::query_as::<_, CatalogRow>(&format!(
                "SELECT {} FROM restaurant_catalog WHERE ST_DWithin(location,{POINT},25000)
                 AND word_similarity($1,search_name) >= 0.5 {filter}
                 ORDER BY round(word_similarity($1,search_name)::numeric,1) DESC, location <-> {POINT} LIMIT $4",
                fields(true)
            ))
            .bind(key)
            .bind(lng)
            .bind(lat)
            .bind(limit)
            .fetch_all(&state.db)
            .await?
        }
        None => {
            sqlx::query_as::<_, CatalogRow>(&format!(
                "SELECT {} FROM restaurant_catalog WHERE $1 <% search_name {filter}
                 ORDER BY word_similarity($1,search_name) DESC,name LIMIT $2",
                fields(false)
            ))
            .bind(key)
            .bind(limit)
            .fetch_all(&state.db)
            .await?
        }
    })
}

pub async fn suggest(
    state: &AppState,
    key: &str,
    location: Option<(f64, f64)>,
) -> ApiResult<Vec<RestaurantSuggestion>> {
    if key.is_empty() {
        return Ok(vec![]);
    }
    let mut rows = match location {
        Some((lat, lng)) => {
            sqlx::query_as::<_, CatalogRow>(&format!(
                "SELECT {} FROM restaurant_catalog WHERE search_name LIKE '%'||$1||'%' ORDER BY location <-> {POINT},similarity(search_name,$1) DESC LIMIT 5",
                fields(true)
            ))
            .bind(key)
            .bind(lng)
            .bind(lat)
            .fetch_all(&state.db)
            .await?
        }
        None => {
            sqlx::query_as::<_, CatalogRow>(&format!(
                "SELECT {} FROM restaurant_catalog WHERE search_name LIKE '%'||$1||'%' ORDER BY similarity(search_name,$1) DESC LIMIT 5",
                fields(false)
            ))
            .bind(key)
            .fetch_all(&state.db)
            .await?
        }
    };
    if rows.is_empty() && key.len() >= 5 {
        rows = fuzzy(state, key, location, "", 5).await?;
    }
    Ok(rows
        .into_iter()
        .map(|row| RestaurantSuggestion {
            id: Some(row.id.clone()),
            label: [row.name.as_str(), row.address.as_str()]
                .iter()
                .filter(|v| !v.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" · "),
            kind: SuggestionKind::Restaurant,
            query: row
                .chain_name
                .clone()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| row.name.clone()),
            latitude: Some(row.latitude),
            longitude: Some(row.longitude),
            chain_key: None,
            branch_count: None,
        })
        .collect())
}

/// Every venue of the catalog with gluten-free options, by a page or by a report: few
/// enough for the map to show them all at any zoom.
pub async fn gluten_free(state: &AppState, limit: i64) -> ApiResult<Vec<Restaurant>> {
    let rows = sqlx::query_as::<_, CatalogRow>(&format!(
        "SELECT {} FROM restaurant_catalog WHERE true {} ORDER BY id LIMIT $1",
        fields(false),
        gluten_filter(GlutenMode::Options)
    ))
    .bind(limit)
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().map(restaurant).collect())
}

/// Every catalog venue inside a map area (`west,south,east,north`), for the map's
/// pins. Favourable places first so a crowded area never leaves them out, then the
/// nearest to the centre, or with `spread` the
/// best-known ones all over the area (the same signs as `prominence`).
/// `$1..$4` = bbox, `$5,$6` = centre (lng, lat), `$7` = limit.
pub async fn area(
    state: &AppState,
    bbox: (f64, f64, f64, f64),
    spread: bool,
    limit: i64,
) -> ApiResult<Vec<Restaurant>> {
    let known = if spread {
        "num_nonnulls(website,phone,photo,cuisine,chain_key,NULLIF(address,''),NULLIF(category='restaurant',false)) DESC, md5(id),"
    } else {
        ""
    };
    let (west, south, east, north) = bbox;
    let rows = sqlx::query_as::<_, CatalogRow>(&format!(
        "SELECT {} FROM restaurant_catalog
         WHERE location && ST_MakeEnvelope($1,$2,$3,$4,4326)::geography
         ORDER BY EXISTS(SELECT 1 FROM restaurant_web_sources w WHERE w.restaurant_id=restaurant_catalog.id) OR EXISTS(SELECT 1 FROM restaurant_gluten_reports r WHERE r.revoked_at IS NULL
                   AND (r.restaurant_id=restaurant_catalog.id OR r.chain_key=restaurant_catalog.chain_key
                        OR r.chain_key='name:'||restaurant_catalog.search_name)) DESC,
                  {known} location <-> ST_SetSRID(ST_MakePoint($5,$6),4326)::geography
         LIMIT $7",
        fields(false)
    ))
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .bind((west + east) / 2.0)
    .bind((south + north) / 2.0)
    .bind(limit)
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().map(restaurant).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, web: &[&str]) -> Restaurant {
        restaurant(CatalogRow {
            id: id.into(),
            name: "Casa Lola".into(),
            address: String::new(),
            latitude: 39.4,
            longitude: -6.3,
            website: None,
            phone: None,
            web: web.iter().map(|w| w.to_string()).collect(),
            chain_key: None,
            chain_name: None,
            imported_at: "t".into(),
            distance_m: None,
            category: "restaurant".into(),
            cuisine: None,
            photo: None,
        })
    }

    #[test]
    fn a_page_gives_options_with_its_link_and_never_a_hundred_per_cent() {
        let none = row("osm_n_1", &[]);
        assert_eq!(none.gluten_support, GlutenSupport::Unknown);
        assert!(!none.comments);

        let own = row("osm_n_1", &["website https://www.casalola.es/carta"]);
        assert_eq!(own.gluten_support, GlutenSupport::GlutenFreeOptions);
        assert_eq!(own.support_source, Some(SupportSource::Website));
        assert!(!own.comments);
        assert_eq!(own.evidence[0].source, "casalola.es");

        let both = row(
            "web_0123456789abcdef",
            &[
                "comments https://celiacos.example/a b",
                "website https://casalola.es/",
            ],
        );
        assert_eq!(both.support_source, Some(SupportSource::Comments));
        assert!(both.comments);
        assert_eq!(both.evidence.len(), 2);
        assert!(both.evidence.iter().all(|e| e.url.is_some()));
        assert!(both.maps_url.contains("mlat=39.4"));
    }
}
