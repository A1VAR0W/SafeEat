//! Notices when a saved product changes: its ingredients, or what the analysis says.
//!
//! The phone remembers what each saved product looked like the last time she saw it,
//! next to its offline copies (same prefix: deleted with them on logout). Her own
//! verdicts are compared by the server.

use std::collections::HashMap;

use leptos::prelude::*;
use safeeat_contracts::{GlutenStatus, Items, Page, Product, VerdictValue};
use serde::{Deserialize, Serialize};

use crate::api;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Look {
    /// Fingerprint of the ingredient list; 0 without one.
    ingredients: u32,
    status: GlutenStatus,
}

/// FNV-1a over letters and digits only: case, spaces and punctuation are no change
/// of recipe. The same on every version of the app.
fn fingerprint(text: &str) -> u32 {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .fold(0x811c_9dc5, |h, c| (h ^ c as u32).wrapping_mul(0x0100_0193))
}

fn look(p: &Product) -> Look {
    let text = p
        .ingredients_original
        .as_deref()
        .or(p.ingredients.as_deref());
    Look {
        ingredients: text.map(fingerprint).unwrap_or(0),
        status: p.assessment.status,
    }
}

const NEW_INGREDIENTS: &str = "Han cambiado los ingredientes: revísalo";
const NEW_INFORMATION: &str = "Ha cambiado lo que se sabe de su gluten: revísalo";

fn difference(before: Option<&Look>, p: &Product) -> Option<&'static str> {
    if let Some(v) = &p.my_verdict {
        if v.ingredients_changed {
            return Some(NEW_INGREDIENTS);
        }
        if v.evidence_changed {
            return Some(NEW_INFORMATION);
        }
    }
    let (before, now) = (before?, look(p));
    // A list or an answer that was missing before is not a change.
    if before.ingredients != 0 && now.ingredients != 0 && before.ingredients != now.ingredients {
        Some(NEW_INGREDIENTS)
    } else if before.status != GlutenStatus::Unknown && before.status != now.status {
        Some(NEW_INFORMATION)
    } else {
        None
    }
}

/// How this account's saved products looked the last time she saw them.
#[derive(Clone)]
pub struct Seen {
    key: String,
    looks: HashMap<String, Look>,
}

impl Seen {
    pub fn load(user_id: &str) -> Self {
        let key = crate::offline::key(user_id, "seen");
        let looks = window()
            .local_storage()
            .ok()
            .flatten()
            .and_then(|s| s.get_item(&key).ok().flatten())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Seen { key, looks }
    }

    fn store(&self) {
        if let (Ok(Some(s)), Ok(raw)) =
            (window().local_storage(), serde_json::to_string(&self.looks))
        {
            // A full storage only loses the notice.
            let _ = s.set_item(&self.key, &raw);
        }
    }

    pub fn change(&self, p: &Product) -> Option<&'static str> {
        difference(self.looks.get(&p.id), p)
    }

    /// Starts watching the products of a saved list; the ones already known keep the
    /// look she last saw.
    pub fn watch(&mut self, items: &[Product]) {
        for p in items {
            self.looks.entry(p.id.clone()).or_insert_with(|| look(p));
        }
        self.store();
    }

    /// She has opened it: this is how it looks now. Only for products already watched.
    pub fn opened(&mut self, p: &Product) {
        if let Some(known) = self.looks.get_mut(&p.id) {
            *known = look(p);
            self.store();
        }
    }
}

/// Saved products that have changed, for the notice on the first screen.
#[derive(Clone, Copy)]
pub struct Changed(pub RwSignal<Vec<Product>>);

/// Looks at the saved products of whoever signs in (or opens the app signed in).
pub fn provide_changes(user: RwSignal<Option<safeeat_contracts::User>>) {
    let changed = RwSignal::new(Vec::new());
    provide_context(Changed(changed));
    let id = Memo::new(move |_| user.with(|u| u.as_ref().map(|u| u.id.clone())));
    Effect::new(move |_| {
        changed.set(Vec::new());
        let Some(id) = id.get() else { return };
        leptos::task::spawn_local(async move {
            let saved = api::get::<Page<Product>>("/favorites/products").await;
            let verdicts = api::get::<Items<Product>>("/products/verdicts").await;
            // Without connection there is nothing new to tell.
            let mut items = saved.map(|p| p.items).unwrap_or_default();
            let mine = verdicts.map(|i| i.items).unwrap_or_default();
            items.extend(mine.into_iter().filter(|p| {
                p.my_verdict
                    .as_ref()
                    .is_some_and(|v| v.verdict == VerdictValue::Safe)
            }));
            let mut seen = Seen::load(&id);
            let mut found: Vec<Product> = Vec::new();
            for p in &items {
                if seen.change(p).is_some() && !found.iter().any(|f| f.id == p.id) {
                    found.push(p.clone());
                }
            }
            seen.watch(&items);
            changed.try_set(found);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_change_is_told() {
        assert_eq!(fingerprint("Arroz, SAL."), fingerprint("arroz (sal)"));
        assert_ne!(fingerprint("Arroz, sal"), fingerprint("Arroz, sal, trigo"));
        let product = |ingredients: Option<&str>, status: &str| -> Product {
            serde_json::from_value(serde_json::json!({
                "id": "off-1", "name": "Galletas", "ingredients": ingredients,
                "assessment": {"status": status, "confidence": 0.0, "reasons": [], "evidence": [], "engineVersion": "1"},
                "quality": {"score": null, "breakdown": [], "explanation": "", "version": "1"},
                "source": "s", "fetchedAt": "t"
            }))
            .unwrap()
        };
        let rice = look(&product(Some("Arroz, sal"), "GLUTEN_FREE"));
        let told = |p: Product| difference(Some(&rice), &p);
        assert_eq!(told(product(Some("arroz; sal"), "GLUTEN_FREE")), None);
        assert_eq!(
            told(product(Some("Arroz, trigo"), "CONTAINS_GLUTEN")),
            Some(NEW_INGREDIENTS)
        );
        assert_eq!(
            told(product(Some("Arroz, sal"), "MAY_CONTAIN_TRACES")),
            Some(NEW_INFORMATION)
        );
        // Not watched yet, or nothing known before.
        assert_eq!(difference(None, &product(None, "UNKNOWN")), None);
        let blank = look(&product(None, "UNKNOWN"));
        assert_eq!(
            difference(Some(&blank), &product(Some("Arroz"), "GLUTEN_FREE")),
            None
        );
    }
}
