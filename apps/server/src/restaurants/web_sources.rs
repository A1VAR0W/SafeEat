//! Gluten-free options found on the web, for `safeeat-server find-gluten-free`:
//!
//! - `website`: the venue's own site is read (home page and menu links) looking for
//!   gluten-free options. No AI.
//!   OpenStreetMap only gives names, addresses and positions: its gluten tag is not used.
//! - `comments`: ChatGPT (the `photo-ai` container) searches the web for places where
//!   coeliacs say they ate gluten free. It only proposes: each page is opened here and
//!   must name the place next to a gluten-free mention, or the place is dropped. One that
//!   is not on OpenStreetMap is added at its address (CartoCiudad, the official geocoder).
//!
//! Google Maps, TripAdvisor and the like are never read: their terms forbid it. Pages
//! come from map data and from a model, so only public addresses are opened, `robots.txt`
//! is obeyed and what they say is data, shown with its link and never as verified.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use futures::StreamExt;
use once_cell::sync::Lazy;
use regex::Regex;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use safeeat_text_norm::search_key;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use url::{Host, Url};

use crate::place_finder::FoundPlace;
use crate::providers::openstreetmap::distance_km;
use crate::restaurants::gluten_free_branches::BRANCHES;

const USER_AGENT: &str = "Mozilla/5.0 (compatible; gluten-free-menu-check/1.0)";
const GEOCODER: &str = "https://www.cartociudad.es/geocoder/api/geocoder/findJsonp";
/// The same name this near the address is the same place; farther is another one.
const SAME_PLACE_KM: f64 = 0.2;
/// This near, half the name is enough: «Celicioso Barquillo» is the «Celicioso» there.
const SAME_DOOR_KM: f64 = 0.05;
/// In the same street, the map and the geocoder can differ by this much.
const SAME_STREET_KM: f64 = 0.6;
/// A page older than this says little about today's kitchen.
const MAX_PAGE_YEARS: i32 = 5;
const SEARCH_WAIT: Duration = Duration::from_secs(3600);
const SEARCH_WAITS: u32 = 8;
/// After an address that ChatGPT found and the recommending page does not give.
const UNSURE_ADDRESS: &str = " (dirección por confirmar)";
const PAGE_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_PAGE: usize = 2_000_000;
const MAX_REDIRECTS: usize = 5;
/// Different sites read at once; each site gets one request at a time.
const SITES_AT_ONCE: usize = 16;
/// Menu pages read after a home page that says nothing.
const MENU_PAGES: usize = 3;
/// A site with more venues than this is a chain: its home page answers for all.
const CHAIN_VENUES: usize = 5;
/// How near the place's name the gluten-free mention must be, in characters.
const NEAR: usize = 600;
/// A bad experience this near the name drops the place.
const BAD_NEAR: usize = 300;
/// How far before a «sin gluten» a beer still tells what it is about, in letters.
const BEER_NEAR: usize = 50;
/// A search takes minutes: longer than the finder's own limit.
const FIND_TIMEOUT: Duration = Duration::from_secs(330);

/// Social networks, review sites and marketplaces: their terms forbid automated reading,
/// or the page speaks of many places at once.
const NOT_READ: &[&str] = &[
    "google.",
    "goo.gl",
    "facebook.com",
    "instagram.com",
    "tripadvisor.",
    "thefork.",
    "eltenedor.",
    "yelp.",
    "celicidad.net",
    "findmeglutenfree.com",
    "twitter.com",
    "x.com",
    "tiktok.com",
    "youtube.com",
    "foursquare.com",
    "just-eat.",
    "glovoapp.com",
    "ubereats.com",
    "deliveroo.",
    "booking.com",
    "wikipedia.org",
    "linktr.ee",
    "portaldetuciudad.",
];

pub struct Town {
    pub name: &'static str,
    lat: f64,
    lng: f64,
    km: f64,
}

pub struct Zone {
    pub key: &'static str,
    /// `[west, south, east, north]`: a box, so it takes in some neighbouring towns.
    area: [f64; 4],
    towns: &'static [Town],
}

const fn town(name: &'static str, lat: f64, lng: f64, km: f64) -> Town {
    Town { name, lat, lng, km }
}

pub const ZONES: &[Zone] = &[
    Zone {
        key: "madrid",
        area: [-4.58, 39.88, -3.05, 41.17],
        towns: &[
            town("Madrid centro (Sol, Malasaña, Chueca, La Latina, Lavapiés)", 40.4170, -3.7050, 2.5),
            town("Madrid (Chamberí, Salamanca, Retiro, Chamartín, Tetuán)", 40.4400, -3.6880, 5.0),
            town("Madrid (Arganzuela, Carabanchel, Latina, Usera, Vallecas, Moratalaz, Ciudad Lineal, Hortaleza, Moncloa)", 40.4100, -3.6950, 12.0),
            town("Alcalá de Henares", 40.4820, -3.3640, 6.0),
            town("Móstoles y Alcorcón", 40.3340, -3.8450, 7.0),
            town("Getafe, Leganés y Fuenlabrada", 40.3080, -3.7650, 9.0),
            town("Pozuelo, Majadahonda, Las Rozas y Boadilla del Monte", 40.4500, -3.8600, 9.0),
            town("Alcobendas y San Sebastián de los Reyes", 40.5450, -3.6350, 6.0),
            town("Collado Villalba, El Escorial y la sierra de Guadarrama", 40.6400, -4.0500, 18.0),
            town("Aranjuez y Chinchón", 40.0900, -3.5200, 14.0),
        ],
    },
    Zone {
        key: "extremadura",
        area: [-7.55, 37.94, -4.65, 40.49],
        towns: &[
            town("Badajoz", 38.8790, -6.9700, 10.0),
            town("Cáceres", 39.4750, -6.3720, 10.0),
            town("Mérida", 38.9160, -6.3440, 8.0),
            town("Plasencia y el Valle del Jerte", 40.0700, -6.0400, 25.0),
            town("Don Benito y Villanueva de la Serena", 38.9650, -5.8300, 12.0),
            town("Almendralejo y Zafra", 38.5500, -6.4100, 25.0),
            town("Trujillo y Guadalupe", 39.4600, -5.6500, 35.0),
            town("Navalmoral de la Mata y la comarca de La Vera", 39.9900, -5.6500, 25.0),
        ],
    },
    Zone {
        key: "cordoba",
        area: [-5.60, 37.18, -3.99, 38.73],
        towns: &[
            town("Córdoba", 37.8850, -4.7790, 10.0),
            town("Lucena, Cabra y Priego de Córdoba", 37.4300, -4.3800, 25.0),
            town("Montilla, Puente Genil y Aguilar de la Frontera", 37.5000, -4.7000, 22.0),
            town("Pozoblanco y el Valle de los Pedroches", 38.3800, -4.8500, 25.0),
        ],
    },
    // Only the venues' own sites: searching comments town by town is for the zones above.
    Zone {
        key: "spain",
        area: [-18.3, 27.5, 4.5, 43.9],
        towns: &[],
    },
];

// ---------- what a page says ----------

/// Visible text of a page, folded: lower case, no accents, single spaces.
fn page_text(html: &str) -> String {
    static HIDDEN: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?is)<script\b.*?</script>|<style\b.*?</style>|<!--.*?-->|<svg\b.*?</svg>")
            .unwrap()
    });
    static BLOCK: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)</?(p|div|li|ul|ol|h[1-6]|br|tr|td|section|article|title|option)\b[^>]*>")
            .unwrap()
    });
    static TAG: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
    let text = HIDDEN.replace_all(html, " ");
    let text = BLOCK.replace_all(&text, " | ");
    fold(&TAG.replace_all(&text, " "))
}

fn fold(text: &str) -> String {
    static ACCENT: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"&([a-zA-Z])(?:acute|grave|tilde|uml|cedil|circ);").unwrap());
    static NUMBER: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"&#(?:x([0-9a-fA-F]{1,6})|([0-9]{1,7}));").unwrap());
    let text = ACCENT.replace_all(text, "$1");
    let text = NUMBER.replace_all(&text, |c: &regex::Captures| {
        let code = match (c.get(1), c.get(2)) {
            (Some(hex), _) => u32::from_str_radix(hex.as_str(), 16).ok(),
            (_, Some(number)) => number.as_str().parse().ok(),
            _ => None,
        };
        code.and_then(char::from_u32).unwrap_or(' ').to_string()
    });
    let text = text
        .replace("&nbsp;", " ")
        .replace("&rsquo;", "'")
        .replace("&amp;", "&");
    let mut out = String::with_capacity(text.len());
    let mut space = true;
    for c in text.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            '’' | '‘' | '´' | '`' => '\'',
            'º' | 'ª' | '¡' | '¿' | '"' | '“' | '”' | '«' | '»' | '\u{ad}' | '\u{200b}' => {
                continue
            }
            c => c,
        };
        if c.is_whitespace() {
            if !space {
                out.push(' ');
            }
            space = true;
        } else {
            out.push(c);
            space = false;
        }
    }
    out
}

static FOOD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"\b(?:pa|pan(?:es)?|panecillos?|pastas?|pizzas?|platos?|opcion(?:e?s)?|menus?|cartas?|postres?|tartas?|tostadas?|bocadillos?|bocatas?|hamburguesas?|burgers?|comidas?|cocina|product[oe]s?|alternativas?|masas?|bases?|dulces?|croquetas?|bread|buns?|dishes|options?|food)\b",
    )
    .unwrap()
});

/// Where folded text offers something gluten free, sentences that deny it left out
/// («no disponemos de opciones sin gluten»). In doubt it is not an offer.
fn offers(text: &str) -> Vec<usize> {
    static OFFER: Lazy<Regex> = Lazy::new(|| {
        Regex::new(
            r"\b(?:sin|sense)[ -]gluten\b|\bsen gluten?\b|\bglutenik gabe\w*|\bgluten[ -]?free\b|\b(?:apt[oae]?s?|opcion(?:e?s)?|menus?|cartas?|platos?|pan(?:es)?|adaptad\w+|adaptamos|alternativas?|especial(?:es)?)\s+(?:\w+\s+){0,3}celiac\w*",
        )
        .unwrap()
    });
    static DENIAL: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"\b(?:no|non|ez|ni|tampoco|ningun\w*|nunca|not?)\b").unwrap());
    let end_of = |c: char| matches!(c, '.' | '|' | '!' | '?' | ';');
    OFFER
        .find_iter(text)
        .filter(|m| {
            let before = &text[..m.start()];
            let after = &text[m.end()..];
            let from = before.rfind(end_of).map_or(0, |i| i + 1);
            let to = after.find(end_of).unwrap_or(after.len());
            // «¿Tenéis opciones sin gluten? No, lo sentimos»: the answer counts too.
            let to = match after[to..].strip_prefix('?') {
                Some(answer) => to + 1 + answer.find(end_of).unwrap_or(answer.len()),
                None => to,
            };
            !DENIAL.is_match(&before[from..])
                && !DENIAL.is_match(&after[..to])
                && (FOOD.is_match(m.as_str()) || !nothing_to_eat(before, after))
        })
        .map(|m| m.start())
        .collect()
}

/// Whether the «sin gluten» between these two texts is a beer's or a soy sauce's: a place
/// that only has that has nothing to eat.
fn nothing_to_eat(before: &str, after: &str) -> bool {
    const BEER: &str = r"cervezas?|cerves[ae]s?|beers?|birras?|canas?|botellin(?:es)?|tercios?|mahou|cruzcampo|estrella (?:galicia|damm)|daura|damm|ambar|alhambra|heineken|san miguel|amstel|moritz|aguila|radler|ales?|ipa|apa|lager|pils\w*|stout|sin alcohol|alcohol[ -]free|sidras?|soja|soy|tamari";
    static LAST_BEER: Lazy<Regex> =
        Lazy::new(|| Regex::new(&format!(r"^.*\b(?:{BEER})\b")).unwrap());
    static BEER_NEXT: Lazy<Regex> =
        Lazy::new(|| Regex::new(&format!(r"^[ :(]*(?:{BEER})\b")).unwrap());
    let near = before
        .char_indices()
        .rev()
        .nth(BEER_NEAR - 1)
        .map_or(before, |(i, _)| &before[i..]);
    BEER_NEXT.is_match(after)
        || LAST_BEER
            .find(near)
            .is_some_and(|beer| !FOOD.is_match(&near[beer.end()..]))
}

/// Where folded text names a place, with or without its «Restaurante».
fn named(text: &str, name: &str) -> Vec<usize> {
    let whole = fold(name).trim().to_string();
    let short = core_words(&whole);
    let exact: Vec<usize> = [whole, short]
        .iter()
        .filter(|n| n.chars().count() >= 4)
        .flat_map(|n| text.match_indices(n.as_str()).map(|(i, _)| i))
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    // «Mesón Los Palacios» is «El mesón de Palacios»: the words that matter, together.
    let words = name_words(name);
    match words.split_first() {
        Some((first, rest)) if words.iter().map(String::len).sum::<usize>() >= 6 => text
            .match_indices(first.as_str())
            .map(|(i, _)| i)
            .filter(|i| {
                let near: String = text[*i..].chars().take(60).collect();
                rest.iter().all(|w| near.contains(w.as_str()))
            })
            .collect(),
        _ => vec![],
    }
}

/// Whether a page names the place and offers gluten free beside it. A list of
/// gluten-free places counts too: then its title says so. Not when someone says beside
/// the name that it went badly, or that it closed.
fn supports(html: &str, name: &str) -> bool {
    static TITLE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?is)<(title|h1)\b[^>]*>(.*?)</(?:title|h1)>").unwrap());
    static BAD: Lazy<Regex> = Lazy::new(|| {
        Regex::new(
            r"\bno (?:\w+ )?recomiend\w*|\bno recomendable|\bintoxic\w*|\bsent(?:o|aron) (?:muy |fatal|mal)|\bmala experiencia|\b(?:riesgo de|hay|existe) contaminacion|\bno (?:controlan|evitan|garantizan|es apto|son aptos)\b|\bcerrad[oa] (?:permanente|definitiva)\w*|\b(?:ha|han) cerrado|\bya no (?:tienen?|ofrecen?|existe|esta)\b",
        )
        .unwrap()
    });
    let text = page_text(html);
    let named = named(&text, name);
    if named.is_empty()
        || BAD
            .find_iter(&text)
            .any(|b| named.iter().any(|n| b.start().abs_diff(*n) <= BAD_NEAR))
    {
        return false;
    }
    let titled = TITLE
        .captures_iter(html)
        .any(|c| !offers(&page_text(&c[2])).is_empty());
    let offered = offers(&text);
    titled
        || named
            .iter()
            .any(|n| offered.iter().any(|o| n.abs_diff(*o) <= NEAR))
}

/// Whether the page says it was written too long ago, in its address or its metadata.
fn too_old(html: &str, url: &str, this_year: i32) -> bool {
    static IN_URL: Lazy<Regex> = Lazy::new(|| Regex::new(r"/(20\d\d)/").unwrap());
    static IN_PAGE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"(?:modified_time|dateModified|published_time|datePublished)"[^0-9<>]{1,20}(20\d\d)-"#)
            .unwrap()
    });
    let year = |c: regex::Captures| c[1].parse::<i32>().ok();
    IN_PAGE
        .captures_iter(html)
        .filter_map(year)
        .max()
        .or_else(|| IN_URL.captures(url).and_then(year))
        .is_some_and(|y| y < this_year - MAX_PAGE_YEARS)
}

/// Whether the page gives that street, or that town, beside the name: a new place takes
/// its position from the address.
fn gives(html: &str, name: &str, words: &HashSet<String>) -> bool {
    let text = page_text(html);
    let named = named(&text, name);
    words.iter().any(|word| {
        text.match_indices(word.as_str())
            .any(|(at, _)| named.iter().any(|n| at.abs_diff(*n) <= NEAR))
    })
}

/// Whether a venue's own page offers gluten free there, and not only in some of the
/// chain's venues («Tiendas para celíacos»).
fn offered_here(html: &str) -> bool {
    static SOME_VENUES: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"\b(?:locales|tiendas) (?:\w+ )?(?:para celiac\w+|sin gluten|gluten[ -]?free)")
            .unwrap()
    });
    let text = page_text(html);
    !offers(&text).is_empty() && !SOME_VENUES.is_match(&text)
}

fn has_branches(site: &Url) -> bool {
    let bare = |url: &Url| {
        url.host_str()
            .map(|h| h.trim_start_matches("www.").to_string())
    };
    BRANCHES
        .iter()
        .any(|b| Url::parse(b.url).is_ok_and(|url| bare(&url) == bare(site)))
}

/// Links of a home page that look like its menu, on the same site.
fn menu_links(html: &str, base: &Url) -> Vec<Url> {
    static LINK: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"(?is)<a\b[^>]*?href\s*=\s*["']([^"'#]+)[^>]*>(.*?)</a>"#).unwrap()
    });
    static MENU: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"gluten|celiac|alergen|carta|menu").unwrap());
    let mut found: Vec<(bool, Url)> = LINK
        .captures_iter(html)
        .filter_map(|c| {
            let link = base.join(c[1].trim()).ok()?;
            let words = fold(&format!("{} {}", link.path(), &c[2]));
            let is_page = !Regex::new(r"(?i)\.(pdf|jpe?g|png|webp|zip)$")
                .unwrap()
                .is_match(link.path());
            (link.host_str() == base.host_str()
                && link.path() != base.path()
                && is_page
                && MENU.is_match(&words))
            .then(|| {
                (
                    !(words.contains("gluten") || words.contains("celiac")),
                    link,
                )
            })
        })
        .collect();
    // The page about coeliacs first.
    found.sort_by_key(|(other, _)| *other);
    let mut seen = HashSet::new();
    found
        .into_iter()
        .filter(|(_, u)| seen.insert(u.path().to_string()))
        .map(|(_, u)| u)
        .take(MENU_PAGES)
        .collect()
}

/// Whether `robots.txt` lets any robot read this path (the longest rule wins).
fn robots_allow(robots: &str, path: &str) -> bool {
    let mut ours = false;
    let mut in_agents = false;
    let mut best = (0usize, true);
    for line in robots.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        if key == "user-agent" {
            ours = (in_agents && ours) || value == "*";
            in_agents = true;
            continue;
        }
        in_agents = false;
        let allow = match key.as_str() {
            "allow" => true,
            "disallow" => false,
            _ => continue,
        };
        if !ours || value.is_empty() {
            continue;
        }
        let rule = format!(
            "^{}",
            regex::escape(value.trim_end_matches('$')).replace(r"\*", ".*")
        );
        let rule = if value.ends_with('$') {
            rule + "$"
        } else {
            rule
        };
        let hit = Regex::new(&rule).is_ok_and(|r| r.is_match(path));
        if hit && (value.len() > best.0 || (value.len() == best.0 && allow)) {
            best = (value.len(), allow);
        }
    }
    best.1
}

// ---------- opening pages ----------

/// Only addresses of the public internet: this runs beside private services.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b)) // carrier NAT and Tailscale
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && (18..20).contains(&b)))
        }
        // Global unicast only (2000::/3), without the ranges that wrap an IPv4 address.
        IpAddr::V6(v6) => {
            let s = v6.segments();
            (s[0] & 0xe000) == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && s[1] < 0x0200)
        }
    }
}

struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|a| is_public(a.ip()))
                .collect();
            if found.is_empty() {
                return Err("no public address".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// A named public site on the usual port (an address written as a number would skip the
/// resolver above), and one that may be read.
fn may_open(url: &Url) -> bool {
    let Some(Host::Domain(host)) = url.host() else {
        return false;
    };
    let host = host.trim_start_matches("www.");
    matches!(url.scheme(), "http" | "https")
        && url.port().is_none()
        && url.username().is_empty()
        && host.contains('.')
        && !NOT_READ.iter().any(|no| {
            // "google." is any country; "x.com" is that site and its subdomains only.
            if no.ends_with('.') {
                host.starts_with(no) || host.contains(&format!(".{no}"))
            } else {
                host == *no || host.ends_with(&format!(".{no}"))
            }
        })
}

struct Web {
    http: reqwest::Client,
}

impl Web {
    fn new() -> Result<Self> {
        let redirects = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > MAX_REDIRECTS || !may_open(attempt.url()) {
                attempt.error("redirect not allowed")
            } else {
                attempt.follow()
            }
        });
        Ok(Self {
            http: reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(PAGE_TIMEOUT)
                .redirect(redirects)
                .dns_resolver(Arc::new(PublicOnly))
                .gzip(true)
                .no_proxy()
                .build()?,
        })
    }

    async fn get(&self, url: &Url) -> Result<(reqwest::StatusCode, Url, String)> {
        ensure!(may_open(url), "not a site to read");
        let mut response = self.http.get(url.clone()).send().await?;
        let (status, last) = (response.status(), response.url().clone());
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_PAGE {
                break;
            }
        }
        Ok((status, last, String::from_utf8_lossy(&body).into_owned()))
    }

    /// The site's rules. Without an answer nothing is read; "not found" means no rules.
    async fn robots(&self, site: &Url) -> Result<String> {
        let (status, _, text) = self.get(&site.join("/robots.txt")?).await?;
        if status.is_success() {
            Ok(text)
        } else if status.is_client_error() {
            Ok(String::new())
        } else {
            bail!("robots.txt answered {status}")
        }
    }

    async fn page(&self, robots: &str, url: &Url) -> Result<(Url, String)> {
        ensure!(robots_allow(robots, url.path()), "robots.txt says no");
        let (status, last, html) = self.get(url).await?;
        ensure!(status.is_success(), "answered {status}");
        Ok((last, html))
    }

    /// The page of a venue's site that offers gluten free, if any.
    async fn offer(&self, robots: &str, home: &Url) -> Result<Option<Url>> {
        // Its gluten-free venues are known one by one.
        if has_branches(home) {
            return Ok(None);
        }
        let (last, html) = self.page(robots, home).await?;
        if offered_here(&html) {
            return Ok(Some(last));
        }
        for link in menu_links(&html, &last) {
            if let Ok((page, html)) = self.page(robots, &link).await {
                if offered_here(&html) {
                    return Ok(Some(page));
                }
            }
        }
        Ok(None)
    }
}

// ---------- the venues' own sites ----------

const IN_ZONE: &str = "location && ST_MakeEnvelope($1,$2,$3,$4,4326)::geography";

fn site_url(raw: &str) -> Option<Url> {
    let raw = raw.split(';').next()?.trim();
    let full = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    Url::parse(&full).ok().filter(may_open)
}

/// What to read, by site: page → venues it answers for.
/// `venues`: id, website, and the chain (or the name) they are known by.
fn sites(venues: Vec<(String, String, String)>) -> Vec<BTreeMap<Url, Vec<String>>> {
    type Site = (HashSet<String>, BTreeMap<Url, Vec<String>>);
    let mut by_host: HashMap<String, Site> = HashMap::new();
    for (id, website, chain) in venues {
        let Some(url) = site_url(&website) else {
            continue;
        };
        let host = url.host_str().unwrap_or_default().to_string();
        let (chains, pages) = by_host.entry(host).or_default();
        chains.insert(chain);
        pages.entry(url).or_default().push(id);
    }
    by_host
        .into_values()
        .map(|(chains, pages)| {
            // Unrelated venues can share a host (a menu service, a shopping centre):
            // its home page says nothing about each of them.
            if pages.len() <= CHAIN_VENUES || chains.len() > 1 {
                return pages;
            }
            let home = pages
                .keys()
                .next()
                .and_then(|u| u.join("/").ok())
                .expect("a site has a home page");
            BTreeMap::from([(home, pages.into_values().flatten().collect())])
        })
        .collect()
}

/// `named`: how the page calls the place, when the map calls it something else.
async fn save(
    db: &PgPool,
    kind: &str,
    ids: &[String],
    url: &str,
    named: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO restaurant_web_sources(restaurant_id,kind,url,named) SELECT unnest($1::text[]),$2,$3,$4
         ON CONFLICT (restaurant_id,kind,url) DO UPDATE SET checked_at=now(),named=EXCLUDED.named",
    )
    .bind(ids)
    .bind(kind)
    .bind(url)
    .bind(named)
    .execute(db)
    .await?;
    Ok(())
}

async fn read_sites(db: &PgPool, web: &Web, zone: &Zone) -> Result<()> {
    let [west, south, east, north] = zone.area;
    let venues = sqlx::query_as::<_, (String, String, String)>(&format!(
        "SELECT id,website,COALESCE(chain_key,search_name,'') FROM restaurant_catalog
         WHERE {IN_ZONE} AND website IS NOT NULL AND category<>'convenience' ORDER BY id"
    ))
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .fetch_all(db)
    .await?;
    let recent: HashSet<String> = sqlx::query_scalar(
        "SELECT url FROM restaurant_web_checks WHERE checked_at > now() - interval '25 days'",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();
    let (total, sites) = (venues.len(), sites(venues));
    let totals = futures::stream::iter(sites)
        .map(|pages| read_site(db, web, pages, &recent))
        .buffer_unordered(SITES_AT_ONCE)
        .fold((0, 0, 0), |sum, result| async move {
            match result {
                Ok(n) => (sum.0 + n.0, sum.1 + n.1, sum.2 + n.2),
                Err(error) => {
                    tracing::warn!(error = format!("{error:#}"), "site not saved");
                    sum
                }
            }
        })
        .await;
    println!(
        "{}: {total} venues with a website; pages read {}, not readable {}, venues with gluten-free options {}",
        zone.key, totals.0, totals.1, totals.2
    );
    Ok(())
}

/// `(pages read, pages that could not be read, venues with options)`.
async fn read_site(
    db: &PgPool,
    web: &Web,
    pages: BTreeMap<Url, Vec<String>>,
    recent: &HashSet<String>,
) -> Result<(usize, usize, usize)> {
    let pages: Vec<_> = pages
        .into_iter()
        .filter(|(url, _)| !recent.contains(url.as_str()))
        .collect();
    let Some((first, _)) = pages.first() else {
        return Ok((0, 0, 0));
    };
    let Ok(robots) = web.robots(first).await else {
        return Ok((0, pages.len(), 0));
    };
    let mut done = (0, 0, 0);
    for (url, ids) in &pages {
        // A site that is down today keeps what it said last time.
        let Ok(offer) = web.offer(&robots, url).await else {
            done.1 += 1;
            continue;
        };
        done.0 += 1;
        sqlx::query(
            "DELETE FROM restaurant_web_sources WHERE kind='website' AND restaurant_id=ANY($1)",
        )
        .bind(ids)
        .execute(db)
        .await?;
        if let Some(page) = offer {
            save(db, "website", ids, page.as_str(), None).await?;
            done.2 += ids.len();
        }
        sqlx::query(
            "INSERT INTO restaurant_web_checks(url) VALUES($1) ON CONFLICT (url) DO UPDATE SET checked_at=now()",
        )
        .bind(url.as_str())
        .execute(db)
        .await?;
    }
    Ok(done)
}

/// The gluten-free venues of chains. One whose own page is gone expires like any other.
async fn read_branches(db: &PgPool, web: &Web) -> Result<()> {
    let mut read = 0;
    for branch in BRANCHES {
        if !matches!(open_page(web, branch.url).await, Ok(html) if fold(&html).contains("glut")) {
            println!("{}, {}: its page is not there", branch.name, branch.address);
            continue;
        }
        let place = FoundPlace {
            name: branch.name.into(),
            town: branch.town.into(),
            address: branch.address.into(),
            url: branch.url.into(),
        };
        let on_map: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM restaurant_catalog WHERE id=$1)")
                .bind(branch.map_id)
                .fetch_one(db)
                .await?;
        let id = if on_map {
            branch.map_id.to_string()
        } else {
            let id = web_id(&place);
            add_place(db, &id, &place, branch.at, true).await?;
            id
        };
        save(db, "website", &[id], branch.url, Some(branch.name)).await?;
        read += 1;
    }
    println!("gluten-free venues of chains: {read} of {}", BRANCHES.len());
    Ok(())
}

// ---------- what coeliacs say ----------

#[derive(sqlx::FromRow, Clone)]
struct Venue {
    id: String,
    name: String,
    address: String,
    lat: f64,
    lng: f64,
}

static KIND: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b(?:restaurante|restaurant|bar|cafeteria|cafe|meson|taberna|taperia|pizzeria|hamburgueseria|asador|pasteleria|panaderia|obrador|confiteria|cerveceria|gastrobar|heladeria|hotel)\b").unwrap()
});

/// The words of a name that tell it from others.
fn name_words(name: &str) -> Vec<String> {
    KIND.replace_all(&fold(name), " ")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3 && !matches!(*w, "los" | "las" | "del"))
        .map(String::from)
        .collect()
}

/// Whether one name is the other with something added.
fn same_door(a: &str, b: &str) -> bool {
    let (a, b) = (name_words(a), name_words(b));
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    !short.is_empty() && short.iter().all(|w| long.contains(w))
}

/// A name without what every place is called («Restaurante», «Bar»...) nor articles.
fn core_name(name: &str) -> String {
    static ARTICLE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"\b(?:el|la|los|las|de|del|y)\b").unwrap());
    search_key(&ARTICLE.replace_all(&KIND.replace_all(&fold(name), " "), " "))
}

/// The same name, or the same but for its kind when only one of them states it:
/// «La Marmita» is «Restaurante La Marmita», but «Bar Galaxia» is not «Hotel Galaxia».
fn same_name(a: &str, b: &str) -> bool {
    if search_key(a) == search_key(b) {
        return true;
    }
    let core = core_name(a);
    let kinds = |name: &str| -> HashSet<String> {
        KIND.find_iter(&fold(name))
            .map(|m| m.as_str().to_string())
            .collect()
    };
    let (ka, kb) = (kinds(a), kinds(b));
    core.len() >= 4
        && core == core_name(b)
        && (ka.is_empty() || kb.is_empty() || !ka.is_disjoint(&kb))
}

/// The words that tell a street from others. A «Plaza de España» only has common ones.
fn street(address: &str) -> HashSet<String> {
    const VAGUE: &[&str] = &["san", "santa", "general", "doctor", "espana", "virgen"];
    const COMMON: &[&str] = &[
        "calle",
        "plaza",
        "avenida",
        "avda",
        "paseo",
        "ronda",
        "carretera",
        "camino",
        "travesia",
        "glorieta",
        "centro",
        "comercial",
        "local",
        "bajo",
        "esquina",
        "con",
        "del",
        "los",
        "las",
        "madrid",
        "caceres",
        "badajoz",
        "cordoba",
        "merida",
    ];
    let words: HashSet<String> = fold(address)
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| w.len() >= 3 && !COMMON.contains(w))
        .map(String::from)
        .collect();
    let clear: HashSet<String> = words
        .iter()
        .filter(|w| !VAGUE.contains(&w.as_str()))
        .cloned()
        .collect();
    if clear.is_empty() {
        words
    } else {
        clear
    }
}

/// The venue the page speaks of, or none: the wrong bar must not get the label.
/// With the position of its address, the one with that name there, or a little farther in
/// the same street. Without it, the one in
/// that street; or, when the map has no street, the only one with that name in the town
/// that was asked for.
fn matching<'a>(
    venues: &'a [Venue],
    town: &Town,
    found: &FoundPlace,
    at: Option<(f64, f64)>,
) -> Option<&'a Venue> {
    let there = street(&found.address);
    if let Some(at) = at {
        return venues
            .iter()
            .map(|v| (distance_km(at, (v.lat, v.lng)), v))
            .filter(|(km, _)| *km <= SAME_STREET_KM)
            .filter(|(km, v)| {
                let same = same_name(&v.name, &found.name);
                same && *km <= SAME_PLACE_KM
                    || (same || same_door(&v.name, &found.name))
                        && (*km <= SAME_DOOR_KM || !street(&v.address).is_disjoint(&there))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, v)| v);
    }
    let same = venues.iter().filter(|v| same_name(&v.name, &found.name));
    let (mut same_street, mut no_street) = (vec![], vec![]);
    for venue in same.filter(|v| distance_km((town.lat, town.lng), (v.lat, v.lng)) <= town.km) {
        let here = street(&venue.address);
        if here.is_empty() || there.is_empty() {
            no_street.push(venue);
        } else if !here.is_disjoint(&there) {
            same_street.push(venue);
        }
    }
    match (same_street.as_slice(), no_street.as_slice()) {
        ([one], _) => Some(one),
        ([], [one]) => {
            let named = fold(&found.town);
            (named.len() >= 4 && fold(town.name).contains(named.trim())).then_some(*one)
        }
        _ => None,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Geocoded {
    #[serde(rename = "type")]
    kind: Option<String>,
    muni: Option<String>,
    address: Option<String>,
    lat: Option<f64>,
    lng: Option<f64>,
}

/// The position of a street number, only when the geocoder found that street in that town
/// (it answers with the nearest thing it knows, sometimes in another province).
fn accepted(answer: &str, found: &FoundPlace) -> Option<(f64, f64)> {
    let json = answer.get(answer.find('{')?..=answer.rfind('}')?)?;
    let place: Geocoded = serde_json::from_str(json).ok()?;
    let same_town = search_key(&place.muni?) == search_key(&found.town);
    let same_street = !street(&place.address?).is_disjoint(&street(&found.address));
    (place.kind.as_deref() == Some("portal") && same_town && same_street)
        .then_some((place.lat?, place.lng?))
}

async fn geocode(web: &Web, found: &FoundPlace) -> Option<(f64, f64)> {
    if !found.address.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut url = Url::parse(GEOCODER).ok()?;
    url.query_pairs_mut()
        .append_pair("q", &format!("{}, {}", found.address, found.town));
    let (status, _, answer) = web.get(&url).await.ok()?;
    status.is_success().then(|| accepted(&answer, found))?
}

fn town_key(town: &str) -> String {
    fold(town).trim().to_string()
}

fn this_year() -> i32 {
    const YEAR_SECONDS: u64 = 31_556_952;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    1970 + (now.as_secs() / YEAR_SECONDS) as i32
}

/// The id of a place that is not on OpenStreetMap: the same every month.
fn web_id(found: &FoundPlace) -> String {
    let key = format!("{}|{}", core_name(&found.name), search_key(&found.town));
    let hash = hex::encode(Sha256::digest(key.as_bytes()));
    format!("web_{}", &hash[..16])
}

fn category(name: &str) -> &'static str {
    let name = fold(name);
    let is = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if is(&["obrador", "panaderia", "pasteleria", "confiteria"]) {
        "bakery"
    } else if is(&["cafe", "heladeria"]) {
        "cafe"
    } else {
        "restaurant"
    }
}

async fn add_place(
    db: &PgPool,
    id: &str,
    found: &FoundPlace,
    at: (f64, f64),
    sure: bool,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO restaurant_catalog(id,region,name,address,category,location)
         VALUES($1,'web',$2,$3,$4,ST_SetSRID(ST_MakePoint($5,$6),4326)::geography)
         ON CONFLICT (id) DO UPDATE SET name=EXCLUDED.name,address=EXCLUDED.address,
           category=EXCLUDED.category,location=EXCLUDED.location,imported_at=now()",
    )
    .bind(id)
    .bind(found.name.trim())
    .bind(format!(
        "{}, {}{}",
        found.address.trim(),
        found.town.trim(),
        if sure { "" } else { UNSURE_ADDRESS }
    ))
    .bind(category(&found.name))
    .bind(at.1)
    .bind(at.0)
    .execute(db)
    .await?;
    Ok(())
}

/// The address of an added place without its town, which every neighbour shares.
fn street_part(address: &str) -> &str {
    let address = address.trim_end_matches(UNSURE_ADDRESS);
    address
        .rsplit_once(", ")
        .map_or(address, |(street, _)| street)
}

async fn venues(db: &PgPool, zone: &Zone) -> Result<Vec<Venue>> {
    let [west, south, east, north] = zone.area;
    Ok(sqlx::query_as::<_, Venue>(&format!(
        "SELECT id,name,address,ST_Y(location::geometry) AS lat,ST_X(location::geometry) AS lng
         FROM restaurant_catalog WHERE category<>'convenience' AND {IN_ZONE}"
    ))
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .fetch_all(db)
    .await?)
}

/// Places added from a page that OpenStreetMap has by now: their pages go to its pin, so
/// there is one and not two.
async fn join_places(db: &PgPool, zone: &Zone) -> Result<()> {
    let (added, venues): (Vec<_>, Vec<_>) = venues(db, zone)
        .await?
        .into_iter()
        .partition(|v| v.id.starts_with("web_"));
    for place in added {
        let found = FoundPlace {
            name: place.name,
            town: String::new(),
            address: street_part(&place.address).to_string(),
            url: String::new(),
        };
        let at = Some((place.lat, place.lng));
        let Some(venue) = matching(&venues, &NOWHERE, &found, at) else {
            continue;
        };
        tracing::debug!(name = found.name, map = venue.name, "joined");
        let mut tx = db.begin().await?;
        sqlx::query(
            "INSERT INTO restaurant_web_sources(restaurant_id,kind,url,checked_at,named)
             SELECT $2,kind,url,checked_at,COALESCE(named,$3) FROM restaurant_web_sources WHERE restaurant_id=$1
             ON CONFLICT DO NOTHING",
        )
        .bind(&place.id)
        .bind(&venue.id)
        .bind(&found.name)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM restaurant_catalog WHERE id=$1 AND region='web'")
            .bind(&place.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Only the position of the place counts when there is one.
const NOWHERE: Town = town("", 0.0, 0.0, 0.0);

async fn ask_places(
    ask: &reqwest::Client,
    finder: &str,
    town: &'static str,
) -> reqwest::Result<Vec<FoundPlace>> {
    ask.post(format!("{}/find", finder.trim_end_matches('/')))
        .body(town)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
}

/// `waits`: how many hours the whole run may still wait for ChatGPT.
async fn search_comments(
    db: &PgPool,
    web: &Web,
    finder: &str,
    zone: &Zone,
    waits: &mut u32,
) -> Result<()> {
    let ask = reqwest::Client::builder().timeout(FIND_TIMEOUT).build()?;
    let mut venues = venues(db, zone).await?;
    venues.retain(|v| !v.id.starts_with("web_"));
    for town in zone.towns {
        let found = loop {
            match ask_places(&ask, finder, town.name).await {
                Ok(found) => break found,
                // The plan's allowance is used up: it comes back within hours.
                Err(error)
                    if *waits > 0
                        && error.status() == Some(reqwest::StatusCode::SERVICE_UNAVAILABLE) =>
                {
                    *waits -= 1;
                    println!("{}: {error}; trying again in an hour", town.name);
                    tokio::time::sleep(SEARCH_WAIT).await;
                }
                Err(error) => {
                    println!("{}: search failed ({error})", town.name);
                    break vec![];
                }
            }
        };
        let proposed = found.len();
        let (mut lost, mut unproven, mut saved, mut added) = (vec![], vec![], 0, 0);
        let mut pages: HashMap<String, Option<String>> = HashMap::new();
        for place in found {
            let html = match pages.entry(place.url.clone()) {
                Entry::Occupied(page) => page.into_mut(),
                Entry::Vacant(page) => page.insert(open_page(web, &place.url).await.ok()),
            };
            let Some(html) = html.as_deref().filter(|html| {
                supports(html, &place.name) && !too_old(html, &place.url, this_year())
            }) else {
                unproven.push(place.name);
                continue;
            };
            let at = geocode(web, &place).await;
            let new = web_id(&place);
            let id = match (matching(&venues, town, &place, at), at) {
                (Some(venue), _) => {
                    tracing::debug!(
                        name = place.name,
                        address = place.address,
                        map = venue.name,
                        map_address = venue.address,
                        "matched"
                    );
                    // OpenStreetMap has it now: one pin, not two.
                    sqlx::query("DELETE FROM restaurant_catalog WHERE id=$1 AND region='web'")
                        .bind(&new)
                        .execute(db)
                        .await?;
                    venue.id.clone()
                }
                (None, Some(at))
                    if gives(html, &place.name, &street(&place.address))
                        || gives(html, &place.name, &HashSet::from([town_key(&place.town)])) =>
                {
                    let sure = gives(html, &place.name, &street(&place.address));
                    if let Err(error) = add_place(db, &new, &place, at, sure).await {
                        // One that cannot be saved must not stop the other towns.
                        println!("{}: not added ({error:#})", place.name);
                        continue;
                    }
                    added += 1;
                    new
                }
                _ => {
                    lost.push(format!(
                        "{} ({}, {})",
                        place.name, place.address, place.town
                    ));
                    continue;
                }
            };
            match save(db, "comments", &[id], &place.url, Some(&place.name)).await {
                Ok(()) => saved += 1,
                Err(error) => println!("{}: not saved ({error:#})", place.name),
            }
        }
        println!(
            "{}: proposed {proposed}, saved {saved} ({added} new on the map); its page does not prove it: {}; no sure position: {}",
            town.name,
            unproven.join(", "),
            lost.join(", ")
        );
    }
    Ok(())
}

async fn open_page(web: &Web, raw: &str) -> Result<String> {
    let url = Url::parse(raw)?;
    let robots = web.robots(&url).await?;
    Ok(web.page(&robots, &url).await?.1)
}

/// Pages found in earlier runs: one that is gone, or no longer says it, is dropped.
async fn recheck_comments(db: &PgPool, web: &Web, zone: &Zone) -> Result<()> {
    let [west, south, east, north] = zone.area;
    let old = sqlx::query_as::<_, (String, String, String)>(&format!(
        "SELECT w.restaurant_id,w.url,COALESCE(w.named,c.name) FROM restaurant_web_sources w
         JOIN restaurant_catalog c ON c.id=w.restaurant_id
         WHERE w.kind='comments' AND w.checked_at < now() - interval '25 days' AND {IN_ZONE}
         ORDER BY w.url"
    ))
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .fetch_all(db)
    .await?;
    let mut open = (String::new(), None);
    for (id, url, name) in old {
        // One page can recommend many places: it is opened once.
        if open.0 != url {
            open = (url.clone(), open_page(web, &url).await.ok());
        }
        // Down today is not gone; it will be tried again next month.
        let Some(html) = &open.1 else { continue };
        let keep = supports(html, &name) && !too_old(html, &url, this_year());
        let sql = if keep {
            "UPDATE restaurant_web_sources SET checked_at=now() WHERE restaurant_id=$1 AND url=$2 AND kind='comments'"
        } else {
            "DELETE FROM restaurant_web_sources WHERE restaurant_id=$1 AND url=$2 AND kind='comments'"
        };
        sqlx::query(sql).bind(id).bind(url).execute(db).await?;
    }
    // Unread for three runs: gone.
    sqlx::query(
        "DELETE FROM restaurant_web_sources WHERE checked_at < now() - interval '100 days'",
    )
    .execute(db)
    .await?;
    // A place that is only here because of a page goes with its last page, and its pages
    // with it when OpenStreetMap has it.
    sqlx::query(
        "DELETE FROM restaurant_web_sources w WHERE w.restaurant_id LIKE 'web\\_%' AND NOT EXISTS(
           SELECT 1 FROM restaurant_catalog c WHERE c.id=w.restaurant_id)",
    )
    .execute(db)
    .await?;
    sqlx::query(
        "DELETE FROM restaurant_catalog c WHERE c.region='web' AND NOT EXISTS(
           SELECT 1 FROM restaurant_web_sources w WHERE w.restaurant_id=c.id)",
    )
    .execute(db)
    .await?;
    Ok(())
}

/// A name without its first generic word, as many pages write it.
fn core_words(name: &str) -> String {
    let folded = fold(name);
    let folded = folded.trim();
    match KIND.find(folded) {
        Some(kind) if kind.start() == 0 => folded[kind.end()..].trim().to_string(),
        _ => folded.to_string(),
    }
}

/// `find-gluten-free <zone>...`; `finder` is the `photo-ai` container, if there is one.
pub async fn run(db: &PgPool, keys: &[&str], finder: Option<&str>) -> Result<()> {
    let mut zones = keys
        .iter()
        .map(|key| {
            ZONES
                .iter()
                .find(|z| z.key == *key)
                .with_context(|| format!("unknown zone {key}"))
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        !zones.is_empty(),
        "zones: madrid, extremadura, cordoba, spain"
    );
    // A chain's home page answers for all its venues and is read once a month: the zone
    // that has them all goes first.
    zones.sort_by_key(|zone| !zone.towns.is_empty());
    let web = Web::new()?;
    let mut waits = SEARCH_WAITS;
    for zone in zones {
        read_sites(db, &web, zone).await?;
        // After the sites: reading a chain's clears what its venues had.
        read_branches(db, &web).await?;
        recheck_comments(db, &web, zone).await?;
        if zone.towns.is_empty() {
            continue;
        }
        // Only the search adds places, so only its zones have any to join.
        join_places(db, zone).await?;
        match finder {
            Some(finder) => search_comments(db, &web, finder, zone, &mut waits).await?,
            None => println!(
                "{}: AI_PHOTO_URL is not set, comments not searched",
                zone.key
            ),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(html: &str) -> bool {
        !offers(&page_text(html)).is_empty()
    }

    #[test]
    fn the_street_of_an_added_place_leaves_its_town_out() {
        assert_eq!(street_part("Calle Mayor, 3, Zafra"), "Calle Mayor, 3");
        assert_eq!(
            street_part(&format!("Calle Mayor, 3, Zafra{UNSURE_ADDRESS}")),
            "Calle Mayor, 3"
        );
    }

    #[test]
    fn an_offer_is_read_and_a_denial_is_not() {
        for yes in [
            "<p>Tenemos pan sin gluten</p>",
            "<li>Opciones para cel&iacute;acos</li>",
            "<h2>GLUTEN-FREE menu</h2>",
            "<p>No cerramos en agosto.</p><p>Platos aptos para celíacos</p>",
            "<p>Cerveza y pan sin gluten</p>",
            "<li>Pan sin gluten</li><li>Cerveza 3 €</li>",
            "<h1>Cervecería Sol</h1><p>Opciones sin gluten</p>",
            "<li>Tostada sin gluten</li>",
        ] {
            assert!(says(yes), "{yes}");
        }
        for no in [
            "<p>Contiene gluten</p>",
            "<p>Alérgenos: gluten, leche</p>",
            "<p>No disponemos de opciones sin gluten</p>",
            "<p>Sin gluten: no disponible</p>",
            "<script>var t='sin gluten'</script>",
            "<p>Si eres celíaco, pregunta</p>",
            // A beer is not something to eat.
            "<li>Cerveza sin gluten 3,85€</li>",
            "<li>Mahou Clásica</li><li>Mahou Sin Gluten 3,5 €</li><li>Agua</li>",
            "<p>Heineken, Amstel 0´0, Cruzcampo Sin Gluten, Águila Sin Filtrar</p>",
            "<li>Dark Ale Julieta Negra (Sin Gluten)</li>",
            "<li>Sin Alcohol</li><li>Sin Gluten</li>",
            "<p>We have gluten free beer</p>",
            // Nor is a sauce.
            "<li>Soja Sin Gluten</li><li>Vinagreta</li>",
            "<li>Extra salsa soja sin gluten 1 €</li>",
        ] {
            assert!(!says(no), "{no}");
        }
    }

    #[test]
    fn offers_are_read_in_every_language_of_spain() {
        for yes in [
            "Totes les nostres burgers es poden demanar sense gluten",
            "Temos pratos sen glute",
            "Glutenik gabeko aukerak",
            "Opcions per a celíacs",
            "Pan de Celiaco 3,00",
            "Agua, vino, cerveza o refrescos *(Opción para celiacos)",
        ] {
            assert!(!offers(&fold(yes)).is_empty(), "{yes}");
        }
        for no in [
            "No tenim opcions sense gluten",
            "Non temos pratos sen glute",
            "Cervesa sense gluten",
            "Teriyaki, Gluten Free Soy, Vinaigrette",
            "¿Tenéis opciones sin gluten? No, lo sentimos.",
        ] {
            assert!(offers(&fold(no)).is_empty(), "{no}");
        }
        assert!(!offers(&fold(
            "¿Tenéis opciones sin gluten? Sí, muchas. No abrimos el lunes."
        ))
        .is_empty());
    }

    #[test]
    fn only_a_chain_is_answered_by_its_home_page() {
        let venues = |chain: fn(usize) -> String| -> Vec<(String, String, String)> {
            (0..=CHAIN_VENUES)
                .map(|n| {
                    (
                        format!("osm_n_{n}"),
                        format!("https://menus.example/{n}"),
                        chain(n),
                    )
                })
                .collect()
        };
        let chain = sites(venues(|_| "goiko".into()));
        assert_eq!(chain[0].keys().map(Url::path).collect::<Vec<_>>(), ["/"]);
        let unrelated = sites(venues(|n| format!("bar {n}")));
        assert_eq!(unrelated[0].len(), CHAIN_VENUES + 1);
    }

    #[test]
    fn a_chain_with_only_some_gluten_free_venues_does_not_mark_them_all() {
        for some in [
            "<a>Carta sin gluten</a><a>*Locales gluten free</a>",
            "<a>Tiendas para celíacos</a><a>Pizzas sin gluten</a>",
        ] {
            assert!(!offered_here(some), "{some}");
        }
        assert!(offered_here("<p>En nuestro local, carta sin gluten</p>"));
        let url = |raw: &str| site_url(raw).unwrap();
        assert!(has_branches(&url("https://goiko.com/es/")));
        assert!(has_branches(&url(
            "https://www.grossonapoletano.com/restaurantes/grosso-madrid-pez/"
        )));
        assert!(!has_branches(&url("https://www.vips.es/")));
    }

    #[test]
    fn each_gluten_free_branch_is_one_place_with_its_own_page() {
        let pages: HashSet<_> = BRANCHES.iter().map(|b| b.url).collect();
        assert_eq!(pages.len(), BRANCHES.len());
        let ids: HashSet<_> = BRANCHES
            .iter()
            .map(|b| match b.map_id {
                "" => web_id(&place(b.name, b.town, b.address)),
                id => id.to_string(),
            })
            .collect();
        assert_eq!(ids.len(), BRANCHES.len());
        for b in BRANCHES {
            assert!(site_url(b.url).is_some(), "{}", b.url);
            assert!((27.0..44.0).contains(&b.at.0) && (-19.0..5.0).contains(&b.at.1));
        }
    }

    #[test]
    fn a_page_must_name_the_place_beside_the_offer() {
        let far = "x ".repeat(NEAR);
        let near = "<p>En Casa Lola comí una pizza sin gluten riquísima</p>";
        assert!(supports(near, "Casa Lola"));
        assert!(!supports(near, "Casa Pepe"));
        assert!(!supports(
            &format!("<p>Casa Lola abre a las 9</p>{far}<p>Otro: pan sin gluten</p>"),
            "Casa Lola"
        ));
        let list = format!("<title>Dónde comer sin gluten</title>{far}<p>Casa Lola</p>");
        assert!(supports(&list, "Casa Lola"));
        // Too short to be sure it is a name.
        assert!(!supports("<p>Oh, pan sin gluten</p>", "Oh"));
    }

    #[test]
    fn only_public_sites_that_allow_it_are_opened() {
        for no in [
            "http://127.0.0.1/",
            "http://[::1]/",
            "http://10.0.0.8/",
            "http://postgres/",
            "https://example.com:8443/",
            "file:///etc/passwd",
            "https://www.google.es/maps",
            "https://maps.google.com/x",
            "https://www.tripadvisor.es/x",
            "https://m.facebook.com/x",
        ] {
            assert!(!may_open(&Url::parse(no).unwrap()), "{no}");
        }
        assert!(may_open(&Url::parse("https://www.netflix.com/").unwrap()));
        for ip in [
            "10.1.1.1",
            "100.100.1.1",
            "169.254.169.254",
            "::1",
            "fd00::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        assert!(is_public("93.184.216.34".parse().unwrap()));
        assert!(is_public("2606:2800:220:1::1".parse().unwrap()));
    }

    #[test]
    fn robots_rules_are_obeyed() {
        let rules = "User-agent: other\nDisallow: /\n\nUser-agent: *\nDisallow: /admin\nDisallow: /*.php$\nAllow: /admin/carta";
        assert!(robots_allow(rules, "/"));
        assert!(!robots_allow(rules, "/admin/x"));
        assert!(robots_allow(rules, "/admin/carta"));
        assert!(!robots_allow(rules, "/a.php"));
        assert!(!robots_allow("User-agent: *\nDisallow: /", "/carta"));
        assert!(robots_allow("", "/carta"));
    }

    #[test]
    fn a_bad_experience_beside_the_name_drops_the_place() {
        let page = |text: &str| format!("<title>Comer sin gluten</title><p>{text}</p>");
        assert!(supports(
            &page("Restaurante Lola: muy rico"),
            "Restaurante Lola"
        ));
        // The page may leave out «Restaurante», or write the name with other marks.
        assert!(supports(&page("D&#8217;Lola, 1º"), "Restaurante D'Lola"));
        assert!(!supports(
            &page("En Casa Lola no lo recomiendo"),
            "Casa Lola"
        ));
        assert!(!supports(&page("Casa Lola ha cerrado"), "Casa Lola"));
    }

    fn place(name: &str, town: &str, address: &str) -> FoundPlace {
        FoundPlace {
            name: name.into(),
            town: town.into(),
            address: address.into(),
            url: "https://example.com".into(),
        }
    }

    #[test]
    fn the_wrong_place_never_gets_the_label() {
        let venue = |id: &str, name: &str, address: &str, lat: f64| Venue {
            id: id.into(),
            name: name.into(),
            address: address.into(),
            lat,
            lng: -6.0,
        };
        let venues = [
            venue("1", "Restaurante Casa Pepe", "Calle Mayor, 1", 40.0),
            venue("2", "Casa Pepe", "Calle Desengaño, 3", 40.01),
            venue("3", "La Tahona", "", 40.0),
            venue("4", "Hotel Galaxia", "", 40.0),
        ];
        let asked = town("Plasencia y el Valle", 40.0, -6.0, 10.0);
        let id =
            |found: FoundPlace, at| matching(&venues, &asked, &found, at).map(|v| v.id.clone());
        let some = |id: &str| Some(id.to_string());
        assert_eq!(
            id(place("Panadería La Tahona", "Plasencia", ""), None),
            some("3")
        );
        // Of another town, or of another kind.
        assert_eq!(id(place("La Tahona", "Zafra", ""), None), None);
        assert_eq!(id(place("Bar Galaxia", "Plasencia", ""), None), None);
        // Two with one name: the street decides, and a different street is another place.
        assert_eq!(id(place("Casa Pepe", "Plasencia", ""), None), None);
        assert_eq!(
            id(place("Casa Pepe", "Plasencia", "C/ Desengaño 3"), None),
            some("2")
        );
        assert_eq!(
            id(place("Casa Pepe", "Plasencia", "Calle Nueva 7"), None),
            None
        );
        // With its position, a longer name at the same door, or the same street.
        assert_eq!(
            id(
                place("Casa Pepe Centro", "Plasencia", ""),
                Some((40.0102, -6.0))
            ),
            some("2")
        );
        assert_eq!(
            id(
                place("Casa Pepe Centro", "Plasencia", ""),
                Some((40.012, -6.0))
            ),
            None
        );
        assert_eq!(
            id(
                place("Casa Pepe", "Plasencia", "C/ Desengaño 9"),
                Some((40.013, -6.0))
            ),
            some("2")
        );
        // With its position, the one that is there.
        assert_eq!(
            id(place("Casa Pepe", "Zafra", ""), Some((40.0101, -6.0))),
            some("2")
        );
        assert_eq!(
            id(place("La Tahona", "Plasencia", ""), Some((40.02, -6.0))),
            None
        );
    }

    #[test]
    fn an_old_page_does_not_count() {
        let old = |html: &str, url: &str| too_old(html, url, 2026);
        assert!(old("", "https://b.com/2007/05/casa.html"));
        assert!(!old("", "https://b.com/2025/12/casa.html"));
        assert!(!old("", "https://b.com/casa"));
        let updated = r#"<meta property="article:published_time" content="2015-01-02"><meta property="article:modified_time" content="2026-03-01">"#;
        assert!(!old(updated, "https://b.com/2015/01/casa"));
        assert!(old(
            r#"{"datePublished":"2016-01-02"}"#,
            "https://b.com/casa"
        ));
    }

    #[test]
    fn a_name_written_another_way_is_the_same_name() {
        let page = "<h1>Sin gluten</h1><p>EL MESÓN DE PALACIOS, en Zafra</p>";
        assert!(supports(page, "Mesón Los Palacios"));
        assert!(!supports(page, "Mesón Los Olivos"));
    }

    #[test]
    fn a_position_is_only_taken_from_that_street_in_that_town() {
        let answer = |kind: &str, muni: &str, address: &str| {
            format!(
                r#"callback({{"type":"{kind}","muni":"{muni}","address":"{address}","lat":38.4,"lng":-6.4,"state":0}})"#
            )
        };
        let found = place("La Rebotica", "Zafra", "Calle Boticas, 12");
        let is = |a: String| accepted(&a, &found).is_some();
        assert!(is(answer("portal", "Zafra", "BOTICAS")));
        assert!(!is(answer("portal", "Zafra", "BUTANO")));
        assert!(!is(answer("portal", "Logroño", "BOTICAS")));
        assert!(!is(answer("callejero", "Zafra", "BOTICAS")));
        assert!(!is("callback()".into()));
    }

    #[test]
    fn a_new_place_needs_the_address_the_page_gives() {
        let page = "<h1>Sin gluten</h1><p>La Rebotica. C/ Boticas, 12</p>";
        let near = |address: &str| gives(page, "Restaurante La Rebotica", &street(address));
        assert!(near("Calle Boticas, 12"));
        assert!(!near("Calle Sevilla, 2"));
        assert!(!street("Plaza de España, 1").is_disjoint(&street("ESPAÑA")));
        let id = web_id(&place("Restaurante La Rebotica", "Zafra", ""));
        assert_eq!(id, web_id(&place("La Rebotica", "zafra", "Calle Boticas")));
        assert_eq!(id.len(), 20);
    }
}
