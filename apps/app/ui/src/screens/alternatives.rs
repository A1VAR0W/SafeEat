//! From a product with gluten to similar ones that declare to be gluten free: the usual
//! name search with its filter on, already written for her to correct.

use leptos::prelude::*;

use crate::history;
use crate::icons;
use crate::nav::{use_nav, Route};
use crate::screens::scan::ProductSearch;
use crate::ui::{Header, Icon};

/// Words that say what a product is, wherever they are in its name.
const KINDS: [&str; 26] = [
    "galleta",
    "galletas",
    "pan",
    "panecillos",
    "tostadas",
    "picos",
    "cerveza",
    "pasta",
    "macarrones",
    "espaguetis",
    "fideos",
    "lasaña",
    "cereales",
    "muesli",
    "barrita",
    "barritas",
    "pizza",
    "bizcocho",
    "magdalenas",
    "croissant",
    "harina",
    "chocolate",
    "croquetas",
    "nuggets",
    "salsa",
    "caldo",
];

/// What kind of thing it is, from its name: «Galletas Príncipe» → «galletas».
/// shortcut: the first words of a Spanish name; use the source's categories if they fall short.
fn kind_of(name: &str, brand: Option<&str>) -> String {
    let brand = brand.unwrap_or_default().to_lowercase();
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| !w.is_empty() && w.parse::<f64>().is_err())
        .skip_while(|w| brand.split(|c: char| !c.is_alphanumeric()).any(|b| b == w))
        .collect();
    let known = words.iter().position(|w| KINDS.contains(&w.as_str()));
    let words = &words[known.unwrap_or(0)..];
    let end = match words.get(1).map(String::as_str) {
        // «pan de molde», «barritas de cereales»
        Some("de") => 3,
        _ => 1,
    };
    words[..end.min(words.len())].join(" ")
}

#[component]
pub fn AlternativesButton(name: String, brand: Option<String>) -> impl IntoView {
    let nav = use_nav();
    let kind = kind_of(&name, brand.as_deref());
    (!kind.is_empty()).then(|| {
        view! {
            <button class="button" on:click=move |_| nav.push(Route::Alternatives(kind.clone()))>
                <Icon svg=icons::SEARCH />"Buscar parecidos sin gluten"
            </button>
        }
    })
}

#[component]
pub fn AlternativesScreen(kind: String) -> impl IntoView {
    let searches = RwSignal::new(history::recent_searches());
    view! {
        <Header title="Parecidos sin gluten".to_string() />
        <section class="stack">
            <p class="muted small">"Productos que declaran ser sin gluten. Cambia la búsqueda si no es lo que quieres y comprueba siempre el envase."</p>
            <ProductSearch searches=searches initial=format!("{kind} sin gluten") />
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kind_is_read_from_the_name() {
        assert_eq!(kind_of("Galletas Príncipe", Some("LU")), "galletas");
        assert_eq!(kind_of("Pan de molde integral", None), "pan de molde");
        assert_eq!(
            kind_of("Príncipe Galletas de Chocolate", Some("LU, Prince")),
            "galletas de chocolate"
        );
        assert_eq!(
            kind_of("Mahou Cerveza 5 estrellas", Some("Mahou")),
            "cerveza"
        );
        assert_eq!(kind_of("33 cl", Some("cl")), "");
    }
}
