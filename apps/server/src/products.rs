//! Products (port of apps/api/src/modules/products) plus SafeEat 2.0 verification:
//! personal verdicts, certification seals, AI label reading and batched name search.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use base64::Engine as _;
use safeeat_contracts::{
    Assessment, Certification, EvidenceSource, Freshness, GlutenStatus, InformationSource, Items,
    LabelReading, NutritionInput, PersonalVerdict, Product, ProductReportCounts, Reason,
    VerdictValue,
};
use safeeat_gluten_engine::{
    analyze, provenance, score_nutrition, Alternative, AlternativeKind, Analysis, Context,
    GlutenInput, Origin,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::ai_check;
use crate::error::{ApiError, ApiResult};
use crate::extract::{is_trusted, AuthUser, JsonBody, MaybeUser, QueryMap};
use crate::metrics;
use crate::permissions::review_note;
use crate::product_lookup;
use crate::providers::food_data_central::enriched_barcode;
use crate::providers::ExternalProduct;
use crate::ratelimit::{per_hour, per_minute, Limit};
use crate::reviews::{self, Kind};
use crate::state::AppState;
use crate::translate::{self, Translation};
use crate::util::{self, now_iso};

const SEARCH_LIMIT: Limit = per_minute("product-search", 15);
const REPORT_LIMIT: Limit = per_hour("product-report", 8);
/// A shopping trip: one photo for each product nobody has stored yet.
const PHOTO_LIMIT: Limit = per_hour("ingredients-photo", 30);
/// By address, so it also stops callers who are not signed in; wide enough not to spend
/// the turns of a trusted account behind the same address.
const LABEL_LIMIT: Limit = per_hour("label-reading", 120);
/// By account: each reading spends the ChatGPT plan logged in on the server.
const LABELS_PER_HOUR: u32 = 30;
/// What the reader writes where it could not read.
pub const UNREAD_MARK: &str = "[ilegible]";
const VERDICT_LIMIT: Limit = per_hour("product-verdict", 60);
pub const COMMUNITY_SOURCE: &str = "Comunidad SafeEat";

#[derive(sqlx::FromRow, Clone)]
pub struct Contribution {
    pub id: Uuid,
    pub product_name: String,
    pub ingredients: String,
}

fn parse(data: Value) -> ApiResult<Product> {
    serde_json::from_value(data).map_err(|error| {
        tracing::error!(%error, "stored product does not match the contract");
        ApiError::internal()
    })
}

fn photo_url(state: &AppState, code: &str, contribution: Uuid) -> String {
    format!(
        "{}/api/v1/products/{code}/ingredients-photo?v={contribution}",
        state.config.api_base()
    )
}

/// Analysis of a label contributed by a user. It can warn (gluten, traces) but it can
/// never say "gluten free": one person's reading of a label is not a declaration by
/// the manufacturer. A "sin gluten" found there stays UNKNOWN with its own reason.
fn community_assessment(ingredients: &str) -> safeeat_contracts::Assessment {
    timed(|| {
        analyze(
            &GlutenInput {
                ingredients: Some(ingredients.into()),
                source: "Etiqueta revisada por un usuario".into(),
                origin: Some(Origin::Ocr),
                reviewed: Some(true),
                ..Default::default()
            },
            Context::default(),
        )
        .without_claim(
            "COMMUNITY_CLAIM_UNVERIFIED",
            "Un usuario ha aportado una etiqueta que dice «sin gluten», pero no está confirmado por el fabricante. Compruébalo en el envase.",
        )
    })
    .assessment
}

/// Deterministic analysis, measured (latency, items resolved by the rules).
fn timed(run: impl FnOnce() -> Analysis) -> Analysis {
    let start = std::time::Instant::now();
    let analysis = run();
    metrics::record_analysis(start.elapsed(), &analysis);
    analysis
}

/// Years after which a source's data is called old, and after which its "sin gluten"
/// is no longer accepted (recipes change; the label in the shop is what counts).
pub const OLD_DATA_YEARS: i64 = 3;
const OLD_CLAIM_YEARS: i64 = 5;

/// Analysis of a provider product. The list shown is analysed first; the record's
/// other texts (original language, English, the Spanish translation) only add caution.
fn analyse_external(external: &ExternalProduct, translation: Option<&Translation>) -> Analysis {
    timed(|| {
        let context = external.context();
        let other = |text: &str| {
            analyze(
                &GlutenInput {
                    ingredients: Some(text.to_string()),
                    ..external.gluten.clone()
                },
                context,
            )
        };
        let mut alternatives: Vec<Alternative> = external
            .alternate_ingredients
            .iter()
            .map(|(label, text)| Alternative {
                label: label.clone(),
                kind: AlternativeKind::SourceList,
                analysis: other(text),
            })
            .collect();
        if let Some(t) = translation {
            alternatives.push(Alternative {
                label: "traducida al español".into(),
                // The engine reads Spanish and English: an English original decides.
                kind: AlternativeKind::Translation {
                    original_readable: t.language == "en",
                },
                analysis: other(&t.text),
            });
        }
        let mut analysis = analyze(&external.gluten, context).with_alternatives(alternatives);
        if let Some(modified) = external
            .last_modified
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        {
            let years = (chrono::Utc::now() - modified).num_days() / 365;
            if years >= OLD_CLAIM_YEARS {
                analysis = analysis.without_claim(
                    "OLD_CLAIM",
                    "La mención «sin gluten» procede de datos de hace más de cinco años: no se tiene en cuenta. Compruébalo en el envase.",
                );
            }
            if years >= OLD_DATA_YEARS {
                analysis.assessment.reasons.push(Reason {
                    code: "OLD_DATA".into(),
                    message: format!(
                        "Los datos de la fuente no se actualizan desde {}. La receta puede haber cambiado: revisa la etiqueta.",
                        modified.format("%Y")
                    ),
                });
            }
        }
        analysis
            .assessment
            .reasons
            .extend(external.provider_reasons.iter().cloned());
        analysis
    })
}

pub async fn latest(state: &AppState, code: &str) -> ApiResult<Option<Contribution>> {
    Ok(sqlx::query_as::<_, Contribution>(
        "SELECT id,product_name,ingredients FROM product_contributions WHERE barcode=$1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(code)
    .fetch_optional(&state.db)
    .await?)
}

async fn latest_many(
    state: &AppState,
    codes: &[String],
) -> ApiResult<HashMap<String, Contribution>> {
    let rows = sqlx::query_as::<_, (String, Uuid, String, String)>(
        "SELECT DISTINCT ON (barcode) barcode,id,product_name,ingredients FROM product_contributions WHERE barcode=ANY($1) ORDER BY barcode,created_at DESC",
    )
    .bind(codes)
    .fetch_all(&state.db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(code, id, product_name, ingredients)| {
            (
                code,
                Contribution {
                    id,
                    product_name,
                    ingredients,
                },
            )
        })
        .collect())
}

fn contributed(state: &AppState, item: Product, contribution: Option<&Contribution>) -> Product {
    let Some(c) = contribution else { return item };
    let barcode = item.barcode.clone().unwrap_or_default();
    let photo = photo_url(state, &barcode, c.id);
    overlay_contribution(item, c, photo)
}

/// Adds a user's label to a provider product without replacing what the provider said.
/// - The provider's ingredients stay; the user's text goes in `community_ingredients`
///   (only when the provider has none is it also shown as the ingredient list).
/// - The user's label changes `assessment` only to warn of gluten or traces the
///   provider did not report; the provider's analysis is then kept in
///   `provider_assessment`. It never makes a product look safer.
fn overlay_contribution(item: Product, c: &Contribution, photo: String) -> Product {
    let community = community_assessment(&c.ingredients);
    let warns = matches!(
        community.status,
        GlutenStatus::ContainsGluten | GlutenStatus::MayContainTraces
    ) && risk(community.status) > risk(item.assessment.status);
    let fills_ingredients = item.ingredients.is_none();
    Product {
        name: if item.name.starts_with("Producto ") {
            c.product_name.clone()
        } else {
            item.name.clone()
        },
        ingredients: if fills_ingredients {
            Some(c.ingredients.clone())
        } else {
            item.ingredients.clone()
        },
        provider_assessment: warns.then(|| item.assessment.clone()),
        assessment: if warns {
            community
        } else if fills_ingredients && item.assessment.status == GlutenStatus::Unknown {
            // Nothing from the provider: show what the user's label says (never green).
            community
        } else {
            item.assessment.clone()
        },
        information_source: if warns || fills_ingredients {
            InformationSource::Community
        } else {
            item.information_source
        },
        community_contribution: true,
        community_ingredients: Some(c.ingredients.clone()),
        ingredients_image_url: Some(photo),
        ..item
    }
}

pub fn community_product(state: &AppState, code: &str, c: &Contribution) -> Product {
    Product {
        id: format!("off-{code}"),
        barcode: Some(code.into()),
        name: c.product_name.clone(),
        brand: None,
        image_url: None,
        ingredients_image_url: Some(photo_url(state, code, c.id)),
        information_source: InformationSource::Community,
        community_contribution: true,
        gluten_reports: None,
        verified_gluten_reports: None,
        ingredients: Some(c.ingredients.clone()),
        assessment: {
            let mut a = community_assessment(&c.ingredients);
            a.provenance = Some(provenance(&a, EvidenceSource::Community));
            a
        },
        nutrition: NutritionInput::default(),
        quality: score_nutrition(&NutritionInput::default()),
        nutri_score: None,
        source: COMMUNITY_SOURCE.into(),
        source_url: None,
        fetched_at: now_iso(),
        stale: false,
        user_created: false,
        my_verdict: None,
        ingredients_original: None,
        ingredients_language: None,
        ai_check: None,
        community_ingredients: Some(c.ingredients.clone()),
        provider_assessment: None,
        ai_review: None,
        freshness: Some(Freshness::Current),
        data_updated_at: None,
    }
}

/// Community report counts for many products in one query.
pub async fn with_reports_many(state: &AppState, items: Vec<Product>) -> ApiResult<Vec<Product>> {
    let ids: Vec<String> = items
        .iter()
        .filter(|p| !p.user_created)
        .map(|p| p.id.clone())
        .collect();
    let items: Vec<Product> = items
        .into_iter()
        .map(|item| Product {
            freshness: Some(freshness(&item)),
            ..item
        })
        .collect();
    if ids.is_empty() {
        return product_lookup::attach(state, ai_check::attach(state, items).await).await;
    }
    let rows = sqlx::query_as::<_, (String, i64, i64, i64, i64)>(
        "WITH reports AS (SELECT r.product_id,r.status,
          EXISTS(SELECT 1 FROM user_roles ur WHERE ur.user_id=r.user_id AND ur.role_code='authorized_celiac')
          OR EXISTS(SELECT 1 FROM review_confirmations c WHERE c.kind='products' AND c.report_id=r.id AND c.revision=r.revision) AS verified
          FROM product_gluten_reports r WHERE r.product_id=ANY($1) AND r.revoked_at IS NULL)
         SELECT product_id,count(*) FILTER (WHERE status='GLUTEN_FREE'),
         count(*) FILTER (WHERE status='CONTAINS_GLUTEN'),
         count(*) FILTER (WHERE status='GLUTEN_FREE' AND verified),
         count(*) FILTER (WHERE status='CONTAINS_GLUTEN' AND verified) FROM reports GROUP BY product_id",
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await?;
    let counts: HashMap<String, (i64, i64, i64, i64)> = rows
        .into_iter()
        .map(|(id, a, b, c, d)| (id, (a, b, c, d)))
        .collect();
    let items: Vec<Product> = items
        .into_iter()
        .map(|item| {
            if item.user_created {
                return item;
            }
            let (free, contains, vfree, vcontains) =
                counts.get(&item.id).copied().unwrap_or_default();
            Product {
                gluten_reports: Some(ProductReportCounts {
                    gluten_free: free,
                    contains_gluten: contains,
                }),
                verified_gluten_reports: Some(ProductReportCounts {
                    gluten_free: vfree,
                    contains_gluten: vcontains,
                }),
                ..item
            }
        })
        .collect();
    product_lookup::attach(state, ai_check::attach(state, items).await).await
}

pub async fn with_reports(state: &AppState, item: Product) -> ApiResult<Product> {
    Ok(with_reports_many(state, vec![item]).await?.remove(0))
}

/// Same hash on save and on read, so a verdict notices later ingredient changes.
/// Hashes the original list, so a new Spanish rendering is not "changed ingredients".
pub fn ingredients_hash(product: &Product) -> String {
    let text = product
        .ingredients_original
        .as_deref()
        .or(product.ingredients.as_deref())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Identity of the food-safety evidence (docs/SAFETY.md, "Invalidación"): the
/// formulation plus allergens, traces, declarations, their provenance and the
/// conclusion the current rules draw from them. A new rules version that reaches the
/// same conclusion does not change it; one that changes the conclusion does.
pub fn evidence_hash(product: &Product) -> String {
    let a = &product.assessment;
    let mut evidence: Vec<String> = a
        .evidence
        .iter()
        .map(|e| serde_json::to_string(e).unwrap_or_default())
        .collect();
    evidence.sort_unstable();
    let key = serde_json::json!({
        "formulation": formulation(product),
        "status": a.status.as_str(),
        "finding": a.finding,
        "certification": a.certification,
        "provenance": a.provenance,
        "evidence": evidence,
    });
    hex::encode(Sha256::digest(key.to_string().as_bytes()))
}

/// Cache older than this, served because the source failed, is not current.
const CACHED_DAYS: i64 = 7;

/// Freshness of data served because the source could not be reached, by its age.
fn cache_freshness(fetched_at: &str) -> Freshness {
    let age = chrono::DateTime::parse_from_rfc3339(fetched_at)
        .map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_days())
        .unwrap_or(i64::MAX);
    if age > CACHED_DAYS {
        Freshness::Outdated
    } else {
        Freshness::Cached
    }
}

/// How current a product's information is, independent of its gluten status.
///
/// `Cached`/`Outdated` come only from `fetch` when the provider failed (`stale` alone
/// also means "the 24 h cache period expired", which says nothing about the source:
/// opening the product refreshes it). Older rules are `OldRules`.
fn freshness(item: &Product) -> Freshness {
    let preview = item
        .assessment
        .reasons
        .iter()
        .any(|r| r.code == "SEARCH_PREVIEW");
    // Older rules first: a cache served during an outage is no reason to trust them.
    if !item.user_created && !preview && outdated(item) {
        return Freshness::OldRules;
    }
    match item.freshness {
        Some(f @ (Freshness::Cached | Freshness::Outdated)) => f,
        _ => Freshness::Current,
    }
}

/// Attach the caller's personal verdicts (never changes the automatic assessment).
pub async fn with_verdicts(
    state: &AppState,
    items: Vec<Product>,
    user: Option<Uuid>,
) -> ApiResult<Vec<Product>> {
    let Some(user) = user else { return Ok(items) };
    let ids: Vec<String> = items.iter().map(|p| p.id.clone()).collect();
    type Row = (
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
    );
    let rows = sqlx::query_as::<_, Row>(&format!(
        "SELECT product_id,verdict,note,ingredients_hash,evidence_hash,{} FROM user_product_verdicts WHERE user_id=$1 AND product_id=ANY($2)",
        util::sql_iso("updated_at")
    ))
    .bind(user)
    .bind(&ids)
    .fetch_all(&state.db)
    .await?;
    let verdicts: HashMap<String, Row> = rows.into_iter().map(|r| (r.0.clone(), r)).collect();
    Ok(items
        .into_iter()
        .map(|item| match verdicts.get(&item.id) {
            Some((_, verdict, note, hash, evidence, updated_at)) => Product {
                my_verdict: Some(PersonalVerdict {
                    verdict: if verdict == "SAFE" {
                        VerdictValue::Safe
                    } else {
                        VerdictValue::Unsafe
                    },
                    note: note.clone(),
                    updated_at: updated_at.clone(),
                    ingredients_changed: hash
                        .as_deref()
                        .is_some_and(|h| h != ingredients_hash(&item)),
                    // Verdicts saved before 2.0.5 have no evidence identity: only the
                    // ingredient check applies to them.
                    evidence_changed: evidence
                        .as_deref()
                        .is_some_and(|h| h != evidence_hash(&item)),
                }),
                ..item
            },
            None => item,
        })
        .collect())
}

pub async fn decorate(state: &AppState, item: Product, user: Option<Uuid>) -> ApiResult<Product> {
    let item = with_reports(state, item).await?;
    Ok(with_verdicts(state, vec![item], user).await?.remove(0))
}

/// Stored product → current view (contribution overlay + reports).
pub async fn hydrate_stored(state: &AppState, data: Value, expired: bool) -> ApiResult<Product> {
    let item = parse(data)?;
    // Analysed by older rules: shown as old data until the product is opened again.
    let item = Product {
        stale: expired || (outdated(&item) && !item.user_created),
        ..item
    };
    let Some(code) = item.barcode.clone() else {
        return Ok(item);
    };
    let c = latest(state, &code).await?;
    let view = match &c {
        Some(c) if item.source == COMMUNITY_SOURCE => community_product(state, &code, c),
        _ => contributed(state, item, c.as_ref()),
    };
    with_reports(state, view).await
}

fn risk(status: GlutenStatus) -> u8 {
    match status {
        GlutenStatus::ContainsGluten => 3,
        GlutenStatus::MayContainTraces => 2,
        GlutenStatus::GlutenFree => 1,
        GlutenStatus::Unknown => 0,
    }
}

/// `translation` is the Spanish view of the ingredients. The analysis runs on the
/// original; the translation is analysed too and wins only when it is more cautious
/// (e.g. "farine de blé" → "harina de trigo"). Returns the ingredients left for the
/// AI too (only those the rules could not classify).
fn from_external(
    external: &ExternalProduct,
    translation: Option<&Translation>,
) -> (Product, Vec<String>) {
    let analysis = analyse_external(external, translation);
    let mut assessment = analysis.assessment;
    // A seal or claim is shown only on a product the analysis accepts as gluten-free:
    // on an UNKNOWN one (old data, no list, an exempt derivative...) or a warning it
    // would read as a green badge. The reasons say why the claim was not accepted.
    assessment.certification = external
        .certification
        .filter(|_| assessment.status == GlutenStatus::GlutenFree);
    let community =
        !external.manufacturer_data && external.gluten.source.starts_with("Open Food Facts");
    let declared_by = if external.manufacturer_data {
        EvidenceSource::Manufacturer
    } else if community || external.information_source == InformationSource::Community {
        EvidenceSource::Community
    } else {
        EvidenceSource::ExternalDeclaration
    };
    if community && assessment.status == GlutenStatus::GlutenFree {
        // A label tag added by the community (often from a front photo) is a
        // declaration someone read, not a verified certification.
        if assessment.certification == Some(Certification::CertifiedSeal) {
            assessment.certification = Some(Certification::GlutenFreeClaim);
            assessment.reasons.push(Reason {
                code: "SEAL_NOT_VERIFIED".into(),
                message: "La fuente indica el símbolo de la espiga barrada, pero es un dato de la comunidad que SafeEat no ha verificado.".into(),
            });
        }
        assessment.reasons.push(Reason {
            code: "COMMUNITY_DATA".into(),
            message: "Dato recogido por la comunidad de Open Food Facts, no por el fabricante. Compruébalo en tu envase.".into(),
        });
    }
    assessment.provenance = Some(provenance(&assessment, declared_by));
    if external.summary_only {
        assessment.reasons.push(Reason {
            code: "SEARCH_PREVIEW".into(),
            message: "Vista previa del buscador. Abre el producto para ver el análisis completo."
                .into(),
        });
    }
    let product = Product {
        id: format!("off-{}", external.barcode),
        barcode: Some(external.barcode.clone()),
        name: external.name.clone(),
        brand: external.brand.clone(),
        image_url: external.image_url.clone(),
        ingredients_image_url: None,
        information_source: external.information_source,
        community_contribution: false,
        gluten_reports: None,
        verified_gluten_reports: None,
        ingredients: translation
            .map(|t| t.text.clone())
            .or_else(|| external.ingredients.clone()),
        assessment,
        nutrition: external.nutrition.clone(),
        quality: score_nutrition(&external.nutrition),
        nutri_score: external.nutri_score.clone(),
        source: external.source.clone(),
        source_url: Some(external.source_url.clone()),
        fetched_at: now_iso(),
        stale: external.summary_only,
        user_created: false,
        my_verdict: None,
        ingredients_original: translation.and(external.ingredients.clone()),
        ingredients_language: translation.map(|t| t.language.clone()),
        ai_check: None,
        community_ingredients: None,
        provider_assessment: None,
        ai_review: None,
        freshness: Some(Freshness::Current),
        data_updated_at: external
            .last_modified
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
    };
    let candidates = if external.summary_only {
        Vec::new()
    } else {
        analysis.ai_candidates
    };
    (product, candidates)
}

/// The analysis stored for a product was made by other rules or another engine.
fn outdated(item: &Product) -> bool {
    item.assessment.engine_version != safeeat_gluten_engine::ENGINE_VERSION
}

fn to_json(item: &Product) -> ApiResult<Value> {
    serde_json::to_value(item).map_err(|_| ApiError::internal())
}

/// Ingredient list compared across fetches, ignoring case, accents and punctuation
/// (so a fixed typo in Open Food Facts is not a new recipe).
fn formulation(product: &Product) -> Option<String> {
    let text = product
        .ingredients_original
        .as_deref()
        .or(product.ingredients.as_deref())?;
    let key: String = safeeat_gluten_engine::normalize(text)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    (!key.is_empty()).then_some(key)
}

/// The source's list changed since the last full fetch: warn that the recipe may have
/// changed (an old package in the cupboard may not match).
async fn note_formulation_change(state: &AppState, item: &mut Product) {
    let Ok(Some(data)) = sqlx::query_scalar::<_, Value>("SELECT data FROM products WHERE id=$1")
        .bind(&item.id)
        .fetch_optional(&state.db)
        .await
    else {
        return;
    };
    let Ok(previous) = serde_json::from_value::<Product>(data) else {
        return;
    };
    let formulation_changed = matches!(
        (formulation(&previous), formulation(item)),
        (Some(before), Some(now)) if before != now
    );
    if formulation_changed {
        item.assessment.reasons.push(Reason {
            code: "INGREDIENTS_CHANGED".into(),
            message: "La lista de ingredientes de la fuente ha cambiado recientemente: puede ser una receta nueva. Comprueba que coincide con tu envase.".into(),
        });
    } else if !outdated(&previous)
        && previous.assessment.status != item.assessment.status
        && previous.assessment.status != GlutenStatus::Unknown
    {
        // Same ingredients, other allergens, traces or declaration: say so instead of
        // silently replacing the earlier conclusion.
        item.assessment.reasons.push(Reason {
            code: "EVIDENCE_CHANGED".into(),
            message: format!(
                "La información de alérgenos, trazas o declaraciones de la fuente ha cambiado (antes: {}). Comprueba tu envase.",
                previous.assessment.status.label().1.to_lowercase()
            ),
        });
    }
}

async fn save(state: &AppState, external: &ExternalProduct, opened: bool) -> ApiResult<Product> {
    let translation = translate::spanish_ingredients(state, &external.language).await;
    let (mut item, candidates) = from_external(external, translation.as_ref());
    note_formulation_change(state, &mut item).await;
    sqlx::query(
        "INSERT INTO products(id,barcode,provider,data,expires_at) VALUES($1,$2,'openfoodfacts',$3,now()+interval '24 hours')
         ON CONFLICT(id) DO UPDATE SET provider='openfoodfacts',data=$3,fetched_at=now(),expires_at=now()+interval '24 hours'",
    )
    .bind(&item.id)
    .bind(&item.barcode)
    .bind(to_json(&item)?)
    .execute(&state.db)
    .await?;
    // After the product row exists: the stored AI queue references it.
    if let Some(items) = ai_check::eligible(&item, &candidates, &external.language) {
        if opened {
            ai_check::enqueue(state, &item, items).await;
        } else {
            ai_check::enqueue_background(state, &item, items).await;
        }
    }
    Ok(item)
}

/// Search previews never overwrite a full product: insert-if-absent, then read back what
/// is stored. A stored analysis made by older rules is not shown: the fresh preview is,
/// and the product is enriched again.
async fn save_previews(state: &AppState, externals: &[ExternalProduct]) -> ApiResult<Vec<Product>> {
    let items: Vec<Product> = externals.iter().map(|e| from_external(e, None).0).collect();
    let ids: Vec<String> = items.iter().map(|p| p.id.clone()).collect();
    let codes: Vec<String> = items
        .iter()
        .map(|p| p.barcode.clone().unwrap_or_default())
        .collect();
    let data: Vec<Value> = items.iter().map(to_json).collect::<ApiResult<_>>()?;
    sqlx::query(
        "INSERT INTO products(id,barcode,provider,data,expires_at)
         SELECT id,barcode,'openfoodfacts',data,now() FROM UNNEST($1::text[],$2::text[],$3::jsonb[]) AS t(id,barcode,data)
         ON CONFLICT DO NOTHING",
    )
    .bind(&ids)
    .bind(&codes)
    .bind(&data)
    .execute(&state.db)
    .await?;
    let rows = sqlx::query_as::<_, (String, Value, bool)>(
        "SELECT id,data,expires_at<now() FROM products WHERE id=ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await?;
    let mut by_id: HashMap<String, (Value, bool)> =
        rows.into_iter().map(|(id, d, e)| (id, (d, e))).collect();
    let mut out = Vec::with_capacity(items.len());
    for preview in items {
        let Some((data, expired)) = by_id.remove(&preview.id) else {
            continue;
        };
        let stored = Product {
            stale: expired,
            ..parse(data)?
        };
        out.push(if outdated(&stored) && stored.source != COMMUNITY_SOURCE {
            preview
        } else {
            stored
        });
    }
    Ok(out)
}

fn not_found_product() -> ApiError {
    ApiError::new(
        404,
        "PRODUCT_NOT_FOUND",
        "No hemos encontrado este producto. Puedes fotografiar sus ingredientes.",
    )
}

struct CachedRow {
    data: Value,
    fresh: bool,
    provider: String,
}

async fn cached(state: &AppState, code: &str) -> ApiResult<Option<CachedRow>> {
    Ok(sqlx::query_as::<_, (Value, bool, String)>(
        "SELECT data,expires_at>now(),provider FROM products WHERE barcode=$1 AND owner_id IS NULL",
    )
    .bind(code)
    .fetch_optional(&state.db)
    .await?
    .map(|(data, fresh, provider)| CachedRow {
        data,
        fresh,
        provider,
    }))
}

async fn from_cache(state: &AppState, code: &str) -> ApiResult<Option<Product>> {
    let row = cached(state, code).await?;
    let contribution = latest(state, code).await?;
    match row {
        Some(row) if row.fresh && (row.provider != "community" || contribution.is_some()) => {
            if row.provider == "community" {
                return Ok(Some(community_product(
                    state,
                    code,
                    contribution.as_ref().expect("checked"),
                )));
            }
            let item = parse(row.data)?;
            // An analysis made by an older engine is not served as fresh: the product
            // is fetched again so a corrected rule reaches cached products at once.
            if outdated(&item) {
                return Ok(None);
            }
            Ok(Some(contributed(state, item, contribution.as_ref())))
        }
        _ => Ok(None),
    }
}

/// Product by barcode: fresh cache, else provider (one request per barcode at a time).
pub async fn barcode(state: &AppState, code: &str) -> ApiResult<Product> {
    load(state, code, true).await
}

/// Search results that are only previews (the search index has no ingredients): fetch
/// the full product in the background so the next list shows the real analysis.
const ENRICH_PER_SEARCH: usize = 5;
/// Product reads kept free for what she opens herself.
const ENRICH_RESERVE: usize = 6;

fn enrich_previews(state: &AppState, items: &[Product]) {
    let codes: Vec<String> = items
        .iter()
        .filter(|p| {
            !p.user_created
                && p.assessment.status == GlutenStatus::Unknown
                && p.assessment
                    .reasons
                    .iter()
                    .any(|r| r.code == "SEARCH_PREVIEW")
        })
        .filter_map(|p| p.barcode.clone())
        .take(ENRICH_PER_SEARCH)
        .collect();
    load_in_background(state, codes, "search preview not enriched");
}

/// Saved products refreshed in the background per list.
const REFRESH_PER_LIST: usize = 5;

/// Saved products (favourites, verdicts) analysed by older rules, e.g. after an engine
/// update: they are shown as old data (never green), so fetch them again in the
/// background, within the provider budget, and the next list shows the new analysis.
/// Then the ones nobody has opened for a week, oldest first: that is how a change of
/// ingredients is noticed without opening them.
pub fn refresh_outdated(state: &AppState, items: &[Product]) {
    load_in_background(state, outdated_codes(items), "saved product not refreshed");
}

fn outdated_codes(items: &[Product]) -> Vec<String> {
    let mut old: Vec<&Product> = items
        .iter()
        .filter(|p| !p.user_created && p.source != COMMUNITY_SOURCE)
        .filter(|p| outdated(p) || cache_freshness(&p.fetched_at) == Freshness::Outdated)
        .collect();
    old.sort_by_key(|p| (!outdated(p), p.fetched_at.clone()));
    old.into_iter()
        .filter_map(|p| p.barcode.clone())
        .take(REFRESH_PER_LIST)
        .collect()
}

fn load_in_background(state: &AppState, codes: Vec<String>, failure: &'static str) {
    if codes.is_empty() {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        for code in codes {
            if state.off.spare_reads() <= ENRICH_RESERVE {
                break;
            }
            if let Err(error) = load(&state, &code, false).await {
                tracing::debug!(code, status = %error.status, "{failure}");
            }
        }
    });
}

async fn load(state: &AppState, code: &str, opened: bool) -> ApiResult<Product> {
    if let Some(hit) = from_cache(state, code).await? {
        return Ok(hit);
    }
    let lock = {
        let mut locks = state.barcode_locks.lock().await;
        locks
            .entry(code.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    };
    let result = {
        let _guard = lock.lock().await;
        match from_cache(state, code).await? {
            Some(hit) => Ok(hit),
            None => fetch(state, code, opened).await,
        }
    };
    state.barcode_locks.lock().await.remove(code);
    result
}

async fn fetch(state: &AppState, code: &str, opened: bool) -> ApiResult<Product> {
    let row = cached(state, code).await?;
    let contribution = latest(state, code).await?;
    match enriched_barcode(&state.off, state.fdc.as_ref(), code).await {
        Ok(Some(external)) => {
            let saved = save(state, &external, opened).await?;
            Ok(contributed(
                state,
                saved,
                latest(state, code).await?.as_ref(),
            ))
        }
        Ok(None) => match latest(state, code).await? {
            Some(c) => Ok(community_product(state, code, &c)),
            None => Err(not_found_product()),
        },
        Err(error) if error.is_provider_unavailable() => {
            if let Some(row) = row.filter(|r| r.provider != "community" || contribution.is_some()) {
                let stored = parse(row.data)?;
                let item = Product {
                    stale: true,
                    freshness: Some(cache_freshness(&stored.fetched_at)),
                    ..stored
                };
                return Ok(contributed(state, item, contribution.as_ref()));
            }
            match latest(state, code).await? {
                Some(c) => Ok(community_product(state, code, &c)),
                None => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

/// Product by id (public, or owned by the caller).
pub async fn get_product(state: &AppState, id: &str, user: Option<Uuid>) -> ApiResult<Product> {
    let row = sqlx::query_as::<_, (Value, Option<String>)>(
        "SELECT data,barcode FROM products WHERE id=$1 AND (owner_id IS NULL OR owner_id=$2)",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let item = match row.1 {
        Some(code) => barcode(state, &code).await?,
        None => parse(row.0)?,
    };
    with_reports(state, item).await
}

fn product_id(value: &str) -> ApiResult<String> {
    util::bounded(value, 0, 80)?;
    Ok(value.to_string())
}

async fn by_barcode(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(code): Path<String>,
) -> ApiResult<Json<Product>> {
    let code = util::barcode_param(&code)?;
    let item = barcode(&state, &code).await?;
    let user = user.map(|u| u.id);
    let item = decorate(&state, item, user).await?;
    Ok(Json(
        product_lookup::ask_if_in_doubt(&state, item, user).await,
    ))
}

/// "Solo sin gluten declarado": food evidence only. A personal verdict never puts a
/// product here (see `is_my_safe_choice`); a certification never does on its own (it is
/// only kept on GLUTEN_FREE assessments); community reports of gluten and data too old
/// to be a current confirmation keep it out.
fn is_gluten_free_choice(item: &Product) -> bool {
    item.assessment.status == GlutenStatus::GlutenFree
        && item.gluten_reports.is_none_or(|r| r.contains_gluten == 0)
        && !matches!(
            item.freshness,
            Some(Freshness::Outdated | Freshness::OldRules)
        )
}

/// "Mis seguros": the user's own SAFE verdicts that still match the product.
fn is_my_safe_choice(item: &Product) -> bool {
    item.my_verdict.as_ref().is_some_and(|v| {
        v.verdict == VerdictValue::Safe && !v.ingredients_changed && !v.evidence_changed
    })
}

async fn search(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    QueryMap(query): QueryMap,
) -> ApiResult<Json<Items<Product>>> {
    let q = util::trimmed(
        query
            .get("q")
            .map(String::as_str)
            .ok_or_else(ApiError::invalid_input)?,
        2,
        100,
    )?;
    let gluten_free = util::query_bool(query.get("glutenFree"))?.unwrap_or(false);
    let my_safe = util::query_bool(query.get("mySafe"))?.unwrap_or(false);
    let externals = state.off.search(&q).await?;
    let items = save_previews(&state, &externals).await?;
    enrich_previews(&state, &items);
    let mut codes: Vec<String> = items.iter().filter_map(|p| p.barcode.clone()).collect();
    let pattern = format!("%{}%", util::like_escape(&q));
    let community = sqlx::query_as::<_, (String, String, String, Uuid)>(
        "SELECT DISTINCT ON (barcode) barcode,product_name,ingredients,id FROM product_contributions
         WHERE product_name ILIKE $1 OR restaurant_brand_name(product_name) LIKE '%'||restaurant_brand_name($2)||'%'
         ORDER BY barcode,created_at DESC LIMIT 20",
    )
    .bind(&pattern)
    .bind(&q)
    .fetch_all(&state.db)
    .await?;
    codes.extend(community.iter().map(|c| c.0.clone()));
    let contributions = latest_many(&state, &codes).await?;
    let mut views: Vec<Product> = items
        .into_iter()
        .map(|item| {
            let code = item.barcode.clone().unwrap_or_default();
            match contributions.get(&code) {
                Some(c) if item.source == COMMUNITY_SOURCE => community_product(&state, &code, c),
                c => contributed(&state, item, c),
            }
        })
        .collect();
    let known: std::collections::HashSet<String> =
        views.iter().filter_map(|p| p.barcode.clone()).collect();
    for (code, product_name, ingredients, id) in community {
        if !known.contains(&code) {
            views.push(community_product(
                &state,
                &code,
                &Contribution {
                    id,
                    product_name,
                    ingredients,
                },
            ));
        }
    }
    let views = with_reports_many(&state, views).await?;
    let mut views = with_verdicts(&state, views, user.map(|u| u.id)).await?;
    if gluten_free {
        views.retain(is_gluten_free_choice);
    }
    if my_safe {
        views.retain(is_my_safe_choice);
    }
    Ok(Json(Items { items: views }))
}

/// The rules' answer on the text of a label photo, however it was read.
const LABEL_SOURCE: &str = "Etiqueta revisada por el usuario";

pub fn label_assessment(source: &str, text: &str, reviewed: bool) -> Assessment {
    timed(|| {
        analyze(
            &GlutenInput {
                ingredients: Some(text.to_string()),
                source: source.into(),
                origin: Some(Origin::Ocr),
                reviewed: Some(reviewed),
                ..Default::default()
            },
            Context::default(),
        )
    })
    .assessment
}

async fn analyze_text(
    State(state): State<AppState>,
    auth: AuthUser,
    JsonBody(body): JsonBody,
) -> ApiResult<Response> {
    let object = util::strict_object(&body, &["name", "text", "reviewed"])?;
    let name = match util::opt_str(object, "name")? {
        Some(n) => util::trimmed(n, 1, 160)?,
        None => "Etiqueta escaneada".into(),
    };
    let text = util::trimmed(util::req_str(object, "text")?, 3, 12000)?;
    // A text with parts nobody could read is not a checked one, whatever the app says.
    let reviewed = util::opt_bool(object, "reviewed")?.unwrap_or(false)
        && !text.to_lowercase().contains(UNREAD_MARK);
    let item = Product {
        id: Uuid::new_v4().to_string(),
        barcode: None,
        name,
        brand: None,
        image_url: None,
        ingredients_image_url: None,
        information_source: InformationSource::Community,
        community_contribution: false,
        gluten_reports: None,
        verified_gluten_reports: None,
        assessment: label_assessment(LABEL_SOURCE, &text, reviewed),
        ingredients: Some(text),
        nutrition: NutritionInput::default(),
        quality: score_nutrition(&NutritionInput::default()),
        nutri_score: None,
        source: "Etiqueta personal".into(),
        source_url: None,
        fetched_at: now_iso(),
        stale: false,
        user_created: true,
        my_verdict: None,
        ingredients_original: None,
        ingredients_language: None,
        ai_check: None,
        community_ingredients: None,
        provider_assessment: None,
        ai_review: None,
        freshness: Some(Freshness::Current),
        data_updated_at: None,
    };
    sqlx::query("INSERT INTO products(id,provider,owner_id,data,expires_at) VALUES($1,'user',$2,$3,now()+interval '30 days')")
        .bind(&item.id)
        .bind(auth.id)
        .bind(to_json(&item)?)
        .execute(&state.db)
        .await?;
    Ok((StatusCode::CREATED, Json(item)).into_response())
}

/// Reads a label photo with ChatGPT and gives the rules' first answer on the copy. The
/// photo is not stored. Trusted accounts only: anyone can register, and each photo is
/// sent with one person's ChatGPT login.
async fn read_label(
    State(state): State<AppState>,
    auth: AuthUser,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<LabelReading>> {
    let object = util::strict_object(&body, &["imageBase64"])?;
    let encoded = util::req_str(object, "imageBase64")?;
    util::bounded(encoded, 100, 2_000_000)?;
    if !is_trusted(&state, auth.id).await? {
        return Err(ApiError::new(
            403,
            "FORBIDDEN",
            "La lectura con ChatGPT solo está disponible para cuentas de confianza.",
        ));
    }
    // By account too: the route's limit goes by network address.
    if let Some(seconds) = state.limiter.wait(
        &format!("label-photo:{}", auth.id),
        std::net::IpAddr::from([0, 0, 0, 0]),
        LABELS_PER_HOUR,
        std::time::Duration::from_secs(3600),
    ) {
        return Err(ApiError::rate_limited_for(seconds));
    }
    let reader = state
        .label_reader
        .as_ref()
        .ok_or_else(ApiError::provider_unavailable)?;
    // Re-encoded: upright, bounded and without the camera's metadata (place, phone).
    let _turn = reader.turn().ok_or_else(ApiError::provider_unavailable)?;
    let photo = normalize_async(decode_jpeg(encoded)?, 2000, 85).await?;
    let reading = reader.read(photo).await.map_err(|error| {
        tracing::warn!(error = format!("{error:#}"), "label reader failed");
        ApiError::provider_unavailable()
    })?;
    // A whole copy with nothing the model takes for gluten is judged as a read label, not
    // as text with holes. The app says who read it and never calls it "gluten free".
    let whole = reading.complete && reading.gluten_words.is_empty();
    let assessment = label_assessment(LABEL_SOURCE, &reading.text, whole);
    Ok(Json(LabelReading {
        readable: reading.readable,
        complete: reading.complete,
        text: reading.text,
        gluten_words: reading.gluten_words,
        assessment,
    }))
}

async fn product(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Product>> {
    let id = product_id(&id)?;
    let user = user.map(|u| u.id);
    let item = get_product(&state, &id, user).await?;
    let item = product_lookup::ask_if_in_doubt(&state, item, user).await;
    Ok(Json(
        with_verdicts(&state, vec![item], user).await?.remove(0),
    ))
}

async fn gluten_report(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Product>> {
    let id = product_id(&id)?;
    let object = util::strict_object(&body, &["status", "note"])?;
    let status = util::req_str(object, "status")?;
    if !matches!(status, "GLUTEN_FREE" | "CONTAINS_GLUTEN") {
        return Err(ApiError::invalid_input());
    }
    let note = util::trimmed(util::opt_str(object, "note")?.unwrap_or(""), 0, 500)?;
    let item = get_product(&state, &id, Some(auth.id)).await?;
    let note = review_note(&state, auth.id, &note).await?;
    if item.barcode.is_none() || item.user_created {
        return Err(ApiError::new(
            400,
            "REPORT_NOT_ALLOWED",
            "Esta ficha no admite revisiones públicas.",
        ));
    }
    let written = sqlx::query(
        "INSERT INTO product_gluten_reports(product_id,user_id,status,note) VALUES($1,$2,$3,$4)
         ON CONFLICT(product_id,user_id) DO UPDATE SET status=$3,note=$4,updated_at=now() WHERE product_gluten_reports.revoked_at IS NULL RETURNING id",
    )
    .bind(&item.id)
    .bind(auth.id)
    .bind(status)
    .bind(&note)
    .fetch_optional(&state.db)
    .await?;
    if written.is_none() {
        return Err(ApiError::new(
            409,
            "REVIEW_REVOKED",
            "Esta revisión ha sido retirada. Contacta con la administración para revisarla.",
        ));
    }
    let item = with_reports(&state, item).await?;
    Ok(Json(
        with_verdicts(&state, vec![item], Some(auth.id))
            .await?
            .remove(0),
    ))
}

// ---------- photos ----------

fn invalid_image() -> ApiError {
    ApiError::new(
        400,
        "INVALID_IMAGE",
        "La foto debe ser JPEG y ocupar menos de 1,5 MB.",
    )
}

/// Strict base64 JPEG (canonical encoding, JPEG magic, ≤1.5 MB).
pub fn decode_jpeg(encoded: &str) -> ApiResult<Vec<u8>> {
    let engine = base64::engine::general_purpose::STANDARD;
    let input = engine.decode(encoded).map_err(|_| invalid_image())?;
    if input.len() > 1_500_000
        || input.len() < 100
        || input[..3] != [0xff, 0xd8, 0xff]
        || engine.encode(&input).trim_end_matches('=') != encoded.trim_end_matches('=')
    {
        return Err(invalid_image());
    }
    Ok(input)
}

/// A phone photo at its usual size; decoded, three bytes a pixel.
const MAX_PIXELS: u64 = 16_000_000;

/// Decode, apply EXIF orientation, fit inside `max`×`max` (never enlarge) and re-encode as JPEG.
pub fn normalize_photo(input: &[u8], max: u32, quality: u8) -> Result<Vec<u8>, String> {
    use image::{ImageDecoder, ImageReader};
    let reader = ImageReader::with_format(std::io::Cursor::new(input), image::ImageFormat::Jpeg);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err("too many pixels".into());
    }
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    if img.width() > max || img.height() > max {
        img = img.resize(max, max, image::imageops::FilterType::Lanczos3);
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&img.to_rgb8())
        .map_err(|e| e.to_string())?;
    Ok(out)
}

pub async fn normalize_async(input: Vec<u8>, max: u32, quality: u8) -> ApiResult<Vec<u8>> {
    tokio::task::spawn_blocking(move || normalize_photo(&input, max, quality))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| {
            ApiError::new(
                400,
                "INVALID_IMAGE",
                "No hemos podido leer la foto. Haz una nueva captura.",
            )
        })
}

async fn upload_photo(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(code): Path<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<Response> {
    let code = util::barcode_param(&code)?;
    let object = util::strict_object(&body, &["name", "ingredients", "imageBase64"])?;
    let name = util::trimmed(util::req_str(object, "name")?, 1, 160)?;
    let ingredients = util::trimmed(util::req_str(object, "ingredients")?, 3, 12000)?;
    let encoded = util::req_str(object, "imageBase64")?;
    util::bounded(encoded, 100, 2_000_000)?;
    let photo = normalize_async(decode_jpeg(encoded)?, 1600, 78).await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO product_contributions(id,barcode,product_name,user_id,ingredients,photo,photo_mime) VALUES($1,$2,$3,$4,$5,$6,'image/jpeg')",
    )
    .bind(id)
    .bind(&code)
    .bind(&name)
    .bind(auth.id)
    .bind(&ingredients)
    .bind(&photo)
    .execute(&state.db)
    .await?;
    let community = community_product(
        &state,
        &code,
        &Contribution {
            id,
            product_name: name,
            ingredients,
        },
    );
    sqlx::query(
        "INSERT INTO products(id,barcode,provider,data,expires_at) VALUES($1,$2,'community',$3,now()+interval '24 hours') ON CONFLICT(barcode) DO NOTHING",
    )
    .bind(format!("off-{code}"))
    .bind(&code)
    .bind(to_json(&community)?)
    .execute(&state.db)
    .await?;
    let item = barcode(&state, &code).await?;
    Ok((StatusCode::CREATED, Json(item)).into_response())
}

async fn ingredients_photo(
    State(state): State<AppState>,
    Path(code): Path<String>,
) -> ApiResult<Response> {
    let code = util::barcode_param(&code)?;
    let photo = sqlx::query_scalar::<_, Vec<u8>>(
        "SELECT photo FROM product_contributions WHERE barcode=$1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&code)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(ApiError::not_found)?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "public, max-age=300"),
        ],
        Body::from(photo),
    )
        .into_response())
}

// ---------- personal verdicts ----------

async fn put_verdict(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Product>> {
    let id = product_id(&id)?;
    let object = util::strict_object(&body, &["verdict", "note"])?;
    let verdict = util::req_str(object, "verdict")?;
    if !matches!(verdict, "SAFE" | "UNSAFE") {
        return Err(ApiError::invalid_input());
    }
    let note = util::trimmed(util::opt_str(object, "note")?.unwrap_or(""), 0, 500)?;
    let item = get_product(&state, &id, Some(auth.id)).await?;
    sqlx::query(
        "INSERT INTO user_product_verdicts(user_id,product_id,verdict,note,ingredients_hash,evidence_hash) VALUES($1,$2,$3,$4,$5,$6)
         ON CONFLICT(user_id,product_id) DO UPDATE SET verdict=$3,note=$4,ingredients_hash=$5,evidence_hash=$6,updated_at=now()",
    )
    .bind(auth.id)
    .bind(&item.id)
    .bind(verdict)
    .bind(&note)
    .bind(ingredients_hash(&item))
    .bind(evidence_hash(&item))
    .execute(&state.db)
    .await?;
    Ok(Json(
        with_verdicts(&state, vec![item], Some(auth.id))
            .await?
            .remove(0),
    ))
}

async fn delete_verdict(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let id = product_id(&id)?;
    sqlx::query("DELETE FROM user_product_verdicts WHERE user_id=$1 AND product_id=$2")
        .bind(auth.id)
        .bind(&id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// "Mis productos": every product with a personal verdict, newest first (from storage, no provider calls).
async fn my_verdicts(
    State(state): State<AppState>,
    auth: AuthUser,
) -> ApiResult<Json<Items<Product>>> {
    let rows = sqlx::query_as::<_, (Value, bool)>(
        "SELECT p.data,p.expires_at<now() FROM user_product_verdicts v JOIN products p ON p.id=v.product_id
         WHERE v.user_id=$1 AND (p.owner_id IS NULL OR p.owner_id=$1) ORDER BY v.updated_at DESC LIMIT 300",
    )
    .bind(auth.id)
    .fetch_all(&state.db)
    .await?;
    let mut items = Vec::with_capacity(rows.len());
    for (data, expired) in rows {
        items.push(hydrate_stored(&state, data, expired).await?);
    }
    refresh_outdated(&state, &items);
    Ok(Json(Items {
        items: with_verdicts(&state, items, Some(auth.id)).await?,
    }))
}

// ---------- reviews ----------

async fn list_reviews(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    util::bounded(&id, 0, 200)?;
    let user = user.map(|u| u.id);
    get_product(&state, &id, user).await?;
    Ok(reviews::list(&state, Kind::Products, &id, None, user)
        .await?
        .into_response())
}

async fn confirm_review(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((id, review)): Path<(String, String)>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Value>> {
    util::bounded(&id, 0, 200)?;
    util::uuid_param(&review)?;
    get_product(&state, &id, Some(auth.id)).await?;
    reviews::confirm(&state, Kind::Products, &id, None, &review, auth.id, &body).await
}

pub fn routes(state: &AppState) -> Router<AppState> {
    use crate::app::{limit, photo_body};
    Router::new()
        .route("/api/v1/products/barcode/{code}", get(by_barcode))
        .route(
            "/api/v1/products/search",
            get(search).route_layer(limit(state, SEARCH_LIMIT)),
        )
        .route("/api/v1/products/analyze-text", post(analyze_text))
        .route(
            "/api/v1/products/read-label",
            post(read_label)
                .route_layer(limit(state, LABEL_LIMIT))
                .layer(photo_body()),
        )
        .route("/api/v1/products/verdicts", get(my_verdicts))
        .route("/api/v1/products/{id}", get(product))
        .route(
            "/api/v1/products/{id}/gluten-report",
            post(gluten_report).route_layer(limit(state, REPORT_LIMIT)),
        )
        .route(
            "/api/v1/products/{id}/ingredients-photo",
            get(ingredients_photo).merge(
                post(upload_photo)
                    .route_layer(limit(state, PHOTO_LIMIT))
                    .layer(photo_body()),
            ),
        )
        .route(
            "/api/v1/products/{id}/verdict",
            put(put_verdict)
                .route_layer(limit(state, VERDICT_LIMIT))
                .merge(axum::routing::delete(delete_verdict)),
        )
        .route("/api/v1/products/{id}/reviews", get(list_reviews))
        .route(
            "/api/v1/products/{id}/reviews/{review}/confirm",
            post(confirm_review).route_layer(limit(state, reviews::CONFIRM_PRODUCT_LIMIT)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::IngredientLanguage;

    fn french(ingredients: &str) -> ExternalProduct {
        ExternalProduct {
            summary_only: false,
            barcode: "3000000000001".into(),
            name: "Biscuits".into(),
            brand: None,
            image_url: None,
            information_source: InformationSource::Api,
            ingredients: Some(ingredients.into()),
            gluten: GlutenInput {
                ingredients: Some(ingredients.into()),
                source: "Open Food Facts".into(),
                origin: Some(Origin::Provider),
                ..Default::default()
            },
            nutrition: NutritionInput::default(),
            nutri_score: None,
            source: "Open Food Facts".into(),
            source_url: "https://world.openfoodfacts.org/product/3000000000001".into(),
            certification: None,
            language: IngredientLanguage {
                code: Some("fr".into()),
                ..Default::default()
            },
            alternate_ingredients: vec![],
            eu_labelling: true,
            manufacturer_data: false,
            last_modified: None,
            provider_reasons: vec![],
        }
    }

    fn label(ingredients: &str) -> Contribution {
        Contribution {
            id: Uuid::nil(),
            product_name: "Galletas".into(),
            ingredients: ingredients.into(),
        }
    }

    fn overlay(provider: Option<&str>, user_label: &str) -> Product {
        let mut ext = french(provider.unwrap_or(""));
        if provider.is_none() {
            ext.ingredients = None;
            ext.gluten.ingredients = None;
        }
        overlay_contribution(
            from_external(&ext, None).0,
            &label(user_label),
            "photo".into(),
        )
    }

    #[test]
    fn a_user_label_never_turns_a_product_gluten_free() {
        // Provider has ingredients and found nothing: its data stays, the label is extra.
        let item = overlay(Some("Arroz, sal."), "Arroz, sal. Sin gluten.");
        assert_eq!(item.assessment.status, GlutenStatus::Unknown);
        assert_eq!(item.ingredients.as_deref(), Some("Arroz, sal."));
        assert_eq!(
            item.community_ingredients.as_deref(),
            Some("Arroz, sal. Sin gluten.")
        );
        assert_eq!(item.information_source, InformationSource::Api);
        assert!(item.community_contribution);
        assert!(item.provider_assessment.is_none());

        // Provider has nothing at all: the label is shown, still not green.
        let item = overlay(None, "Arroz, sal. Sin gluten.");
        assert_eq!(item.assessment.status, GlutenStatus::Unknown);
        assert_eq!(item.information_source, InformationSource::Community);
        assert!(item
            .assessment
            .reasons
            .iter()
            .any(|r| r.code == "COMMUNITY_CLAIM_UNVERIFIED"));
        assert_eq!(
            community_product_status("Sin gluten"),
            GlutenStatus::Unknown
        );
    }

    fn community_product_status(text: &str) -> GlutenStatus {
        community_assessment(text).status
    }

    #[test]
    fn a_user_label_can_only_add_a_warning_and_keeps_the_original() {
        let item = overlay(Some("Arroz, sal. Sin gluten."), "Harina de trigo, sal.");
        assert_eq!(item.assessment.status, GlutenStatus::ContainsGluten);
        assert_eq!(
            item.provider_assessment.as_ref().map(|a| a.status),
            Some(GlutenStatus::GlutenFree)
        );
        assert_eq!(item.ingredients.as_deref(), Some("Arroz, sal. Sin gluten."));
        assert_eq!(item.information_source, InformationSource::Community);

        // A provider warning is never weakened by a user's label.
        let item = overlay(Some("Harina de trigo."), "Sin gluten.");
        assert_eq!(item.assessment.status, GlutenStatus::ContainsGluten);
        assert!(item.provider_assessment.is_none());
        let item = overlay(Some("Arroz. Puede contener trigo."), "Arroz. Sin gluten.");
        assert_eq!(item.assessment.status, GlutenStatus::MayContainTraces);
    }

    #[test]
    fn translation_only_makes_the_assessment_more_cautious() {
        // The engine has no Polish vocabulary: "mąka pszenna" alone is UNKNOWN.
        let ext = french("Mąka pszenna, cukier, masło.");
        assert_eq!(
            from_external(&ext, None).0.assessment.status,
            GlutenStatus::Unknown
        );
        let t = Translation {
            text: "Harina de trigo, azúcar, mantequilla.".into(),
            language: "fr".into(),
        };
        let item = from_external(&ext, Some(&t)).0;
        assert_eq!(item.assessment.status, GlutenStatus::ContainsGluten);
        assert_eq!(item.ingredients.as_deref(), Some(t.text.as_str()));
        assert_eq!(
            item.ingredients_original.as_deref(),
            Some("Mąka pszenna, cukier, masło.")
        );
        assert_eq!(item.ingredients_language.as_deref(), Some("fr"));
        // The verdict hash follows the original, not the rendering.
        assert_eq!(
            ingredients_hash(&item),
            ingredients_hash(&from_external(&ext, None).0)
        );

        // A translated "sin gluten" never upgrades an UNKNOWN original.
        let claim = Translation {
            text: "Harina de arroz. Sin gluten.".into(),
            language: "fr".into(),
        };
        let ext = french("Farine de riz.");
        assert_eq!(
            from_external(&ext, Some(&claim)).0.assessment.status,
            GlutenStatus::Unknown
        );
    }

    /// Regression (PRE, 2.0.2): Kimbo «Patatas fritas sabor a Toreras» was shown as
    /// "La IA ve posible gluten". Real Open Food Facts record, end to end.
    #[test]
    fn kimbo_8410044005008_end_to_end() {
        let raw: Value =
            serde_json::from_str(include_str!("../tests/fixtures/off-8410044005008.json")).unwrap();
        let ext = crate::providers::open_food_facts::normalize_off(&raw["product"]).unwrap();
        let (item, candidates) = from_external(&ext, None);
        let a = &item.assessment;
        assert_eq!(a.status, GlutenStatus::Unknown);
        assert_eq!(
            a.finding,
            Some(safeeat_contracts::GlutenFinding::NoGlutenIdentified)
        );
        assert_eq!(
            a.reasons[0].message,
            "No se han identificado ingredientes que declaren gluten. Sin embargo, no disponemos de información suficiente para confirmar que el producto sea apto para celíacos."
        );
        assert_eq!(
            a.reasons[1].message,
            "La dextrosa no representa por sí misma un motivo de alerta por gluten. Los aromas naturales tampoco demuestran la presencia de gluten. Comprueba la información de alérgenos y posibles trazas del envase."
        );
        assert!(a.certification.is_none());
        assert_eq!(a.engine_version, safeeat_gluten_engine::ENGINE_VERSION);
        // Nothing is left for the AI, so it is never asked and shows nothing.
        assert!(candidates.is_empty());
        assert!(ai_check::eligible(&item, &candidates, &ext.language).is_none());
        let text = serde_json::to_string(&item).unwrap().to_lowercase();
        assert!(!text.contains("posible gluten") && !text.contains("\"sin gluten\""));
    }

    #[test]
    fn community_data_is_a_declaration_not_a_verified_seal() {
        let mut ext = french("Riz, sucre.");
        ext.gluten.declaration = Some("sin gluten".into());
        ext.certification = Some(Certification::CertifiedSeal);
        let item = from_external(&ext, None).0;
        assert_eq!(item.assessment.status, GlutenStatus::GlutenFree);
        assert_eq!(
            item.assessment.certification,
            Some(Certification::GlutenFreeClaim)
        );
        assert!(item
            .assessment
            .reasons
            .iter()
            .any(|r| r.code == "SEAL_NOT_VERIFIED"));
        ext.manufacturer_data = true;
        let item = from_external(&ext, None).0;
        assert_eq!(
            item.assessment.certification,
            Some(Certification::CertifiedSeal)
        );
        // A claim that is not accepted shows no seal (no green box, no "sin gluten" filter).
        ext.manufacturer_data = false;
        ext.last_modified = Some(chrono::Utc::now().timestamp() - 6 * 366 * 86_400);
        let item = from_external(&ext, None).0;
        assert_eq!(item.assessment.status, GlutenStatus::Unknown);
        assert!(item.assessment.certification.is_none());
        assert!(!is_gluten_free_choice(&item));
        ext.last_modified = None;
        ext.ingredients = None;
        ext.gluten.ingredients = None;
        let item = from_external(&ext, None).0;
        assert_eq!(item.assessment.status, GlutenStatus::Unknown);
        assert!(item.assessment.certification.is_none());
        // USDA data is not "community data of Open Food Facts".
        let mut usda = french("Rice, sugar.");
        usda.gluten.source = "USDA FoodData Central".into();
        usda.gluten.declaration = Some("gluten free".into());
        let item = from_external(&usda, None).0;
        assert!(!item
            .assessment
            .reasons
            .iter()
            .any(|r| r.code == "COMMUNITY_DATA"));
    }

    #[test]
    fn old_data_is_flagged_and_an_old_claim_is_not_accepted() {
        let mut ext = french("Riz, sucre.");
        ext.gluten.declaration = Some("sin gluten".into());
        let years_ago = |y: i64| Some(chrono::Utc::now().timestamp() - y * 366 * 86_400);
        ext.last_modified = years_ago(4);
        let item = from_external(&ext, None).0;
        assert_eq!(item.assessment.status, GlutenStatus::GlutenFree);
        assert!(item.assessment.reasons.iter().any(|r| r.code == "OLD_DATA"));
        ext.last_modified = years_ago(6);
        let item = from_external(&ext, None).0;
        assert_eq!(item.assessment.status, GlutenStatus::Unknown);
        assert!(item
            .assessment
            .reasons
            .iter()
            .any(|r| r.code == "OLD_CLAIM"));
    }

    #[test]
    fn the_original_language_text_can_only_add_caution() {
        // Spanish list shown; the French original mentions wheat the translation lost.
        let mut ext = french("Galleta de arroz, azúcar.");
        ext.alternate_ingredients = vec![(
            "en el idioma original (fr)".into(),
            "Galette de riz, sucre, farine de blé.".into(),
        )];
        let item = from_external(&ext, None).0;
        assert_eq!(item.assessment.status, GlutenStatus::ContainsGluten);
        assert_eq!(
            item.assessment.finding,
            Some(safeeat_contracts::GlutenFinding::Contradictory)
        );
        assert!(item
            .assessment
            .reasons
            .iter()
            .any(|r| r.code == "TEXTS_DISAGREE"));
    }

    #[test]
    fn analyses_by_older_rules_are_outdated() {
        let mut item = from_external(&french("Riz."), None).0;
        assert!(!outdated(&item));
        item.assessment.engine_version = "1.1.0".into();
        assert!(outdated(&item));
    }

    fn with_status(text: &str, declaration: Option<&str>) -> Product {
        let mut ext = french(text);
        ext.gluten.declaration = declaration.map(str::to_string);
        from_external(&ext, None).0
    }

    fn verdict(value: VerdictValue, changed: bool) -> Option<PersonalVerdict> {
        Some(PersonalVerdict {
            verdict: value,
            note: String::new(),
            updated_at: now_iso(),
            ingredients_changed: changed,
            evidence_changed: false,
        })
    }

    /// Regression (audit 2.1): a personal SAFE put products with declared gluten in
    /// "Solo sin gluten declarado". Every status × personal verdict combination.
    #[test]
    fn the_gluten_free_filter_uses_food_evidence_only() {
        let products = [
            (
                with_status("Riz, sucre.", Some("sin gluten")),
                GlutenStatus::GlutenFree,
            ),
            (
                with_status("Harina de trigo, azúcar.", None),
                GlutenStatus::ContainsGluten,
            ),
            (
                with_status("Arroz, azúcar. Puede contener trazas de trigo.", None),
                GlutenStatus::MayContainTraces,
            ),
            (
                with_status("Patatas, aceite, sal.", None),
                GlutenStatus::Unknown,
            ),
        ];
        let verdicts = [
            None,
            verdict(VerdictValue::Safe, false),
            verdict(VerdictValue::Safe, true),
            verdict(VerdictValue::Unsafe, false),
        ];
        for (base, status) in &products {
            assert_eq!(base.assessment.status, *status);
            for v in &verdicts {
                let item = Product {
                    my_verdict: v.clone(),
                    freshness: Some(Freshness::Current),
                    ..base.clone()
                };
                assert_eq!(
                    is_gluten_free_choice(&item),
                    *status == GlutenStatus::GlutenFree,
                    "{status:?} with {v:?}"
                );
                let mine = v
                    .as_ref()
                    .is_some_and(|v| v.verdict == VerdictValue::Safe && !v.ingredients_changed);
                assert_eq!(is_my_safe_choice(&item), mine, "{status:?} with {v:?}");
            }
        }
        let free = products[0].0.clone();
        // Community reports of gluten and data too old to confirm keep it out.
        let reported = Product {
            gluten_reports: Some(ProductReportCounts {
                gluten_free: 0,
                contains_gluten: 1,
            }),
            ..free.clone()
        };
        assert!(!is_gluten_free_choice(&reported));
        for (f, kept) in [
            (Freshness::Current, true),
            (Freshness::Cached, true),
            (Freshness::Outdated, false),
            (Freshness::OldRules, false),
        ] {
            let item = Product {
                freshness: Some(f),
                ..free.clone()
            };
            assert_eq!(is_gluten_free_choice(&item), kept, "{f:?}");
        }
        // A personal verdict pending review is not "mine safe".
        let mut pending = free.clone();
        pending.my_verdict = verdict(VerdictValue::Safe, false);
        pending.my_verdict.as_mut().unwrap().evidence_changed = true;
        assert!(!is_my_safe_choice(&pending));
    }

    #[test]
    fn provenance_says_who_stands_behind_the_status() {
        let community = with_status("Riz, sucre.", Some("sin gluten"));
        assert_eq!(
            community.assessment.provenance,
            Some(EvidenceSource::Community)
        );
        let mut ext = french("Riz, sucre.");
        ext.gluten.declaration = Some("sin gluten".into());
        ext.manufacturer_data = true;
        assert_eq!(
            from_external(&ext, None).0.assessment.provenance,
            Some(EvidenceSource::Manufacturer)
        );
        let mut usda = french("Rice, sugar.");
        usda.gluten.source = "USDA FoodData Central".into();
        usda.gluten.declaration = Some("gluten free".into());
        assert_eq!(
            from_external(&usda, None).0.assessment.provenance,
            Some(EvidenceSource::ExternalDeclaration)
        );
        assert_eq!(
            with_status("Patatas, aceite, sal.", None)
                .assessment
                .provenance,
            Some(EvidenceSource::Automatic)
        );
        let mut empty = french("x");
        empty.ingredients = None;
        empty.gluten.ingredients = None;
        assert_eq!(
            from_external(&empty, None).0.assessment.provenance,
            Some(EvidenceSource::Insufficient)
        );
    }

    #[test]
    fn evidence_identity_follows_food_data_not_rule_versions() {
        let a = with_status("Arroz, azúcar.", None);
        let same = with_status("Arroz, azúcar.", None);
        assert_eq!(evidence_hash(&a), evidence_hash(&same));
        let mut rules = a.clone();
        rules.assessment.engine_version = "9.9.9".into();
        assert_eq!(evidence_hash(&a), evidence_hash(&rules));
        let traces = with_status("Arroz, azúcar. Puede contener trazas de trigo.", None);
        assert_eq!(ingredients_hash(&a), {
            // Same list, a trace statement added after it.
            let mut t = traces.clone();
            t.ingredients = a.ingredients.clone();
            ingredients_hash(&t)
        });
        assert_ne!(evidence_hash(&a), evidence_hash(&traces));
        let claim = with_status("Arroz, azúcar.", Some("sin gluten"));
        assert_ne!(evidence_hash(&a), evidence_hash(&claim));
    }

    #[test]
    fn saved_products_by_older_rules_are_refreshed() {
        let mut old = with_status("Riz, sucre.", Some("sin gluten"));
        old.barcode = Some("8410000000001".into());
        old.assessment.engine_version = "1.2.0+rules.2026.11.13".into();
        let days_ago = |d: i64| (chrono::Utc::now() - chrono::Duration::days(d)).to_rfc3339();
        old.fetched_at = days_ago(1);
        let mut current = old.clone();
        current.barcode = Some("8410000000002".into());
        current.assessment.engine_version = safeeat_gluten_engine::ENGINE_VERSION.into();
        // Current rules, but nobody has looked at it for a month.
        let mut forgotten = current.clone();
        forgotten.barcode = Some("8410000000004".into());
        forgotten.fetched_at = days_ago(30);
        let mut mine = old.clone();
        mine.barcode = Some("8410000000003".into());
        mine.user_created = true;
        let codes = outdated_codes(&[forgotten, old.clone(), current, mine]);
        assert_eq!(codes, ["8410000000001", "8410000000004"]);
        let many: Vec<Product> = (0..20).map(|_| old.clone()).collect();
        assert_eq!(outdated_codes(&many).len(), REFRESH_PER_LIST);
    }

    #[test]
    fn freshness_is_independent_of_the_status() {
        let mut item = with_status("Riz, sucre.", Some("sin gluten"));
        assert_eq!(freshness(&item), Freshness::Current);
        let days_ago = |d: i64| {
            (chrono::Utc::now() - chrono::Duration::days(d))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        };
        // An expired 24 h cache period alone (favourites, search) is not old data.
        item.stale = true;
        item.fetched_at = days_ago(30);
        item.freshness = Some(Freshness::Current);
        assert_eq!(freshness(&item), Freshness::Current);
        // Served because the provider failed: by age.
        assert_eq!(cache_freshness(&days_ago(2)), Freshness::Cached);
        assert_eq!(cache_freshness(&days_ago(10)), Freshness::Outdated);
        assert_eq!(cache_freshness("not a date"), Freshness::Outdated);
        item.freshness = Some(cache_freshness(&days_ago(10)));
        assert_eq!(freshness(&item), Freshness::Outdated);
        item.freshness = Some(Freshness::Cached);
        assert_eq!(freshness(&item), Freshness::Cached);
        // Older rules win over a recent cache: never green again during an outage.
        item.assessment.engine_version = "1.1.0".into();
        assert_eq!(freshness(&item), Freshness::OldRules);
        item.assessment.engine_version = safeeat_gluten_engine::ENGINE_VERSION.into();
        // Still GLUTEN_FREE: an old cache never turns into a warning by itself.
        assert_eq!(item.assessment.status, GlutenStatus::GlutenFree);
        item.freshness = Some(Freshness::Current);
        item.assessment.engine_version = "1.1.0".into();
        assert_eq!(freshness(&item), Freshness::OldRules);
    }
}
