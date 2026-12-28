//! The questions of a restaurant review: what matters to a coeliac and a text often
//! forgets. All optional; a review that answers one needs no written reason.

use leptos::prelude::*;
use safeeat_contracts::{CommunityReview, RestaurantReportCounts};
use serde_json::{json, Value};

use crate::icons;
use crate::ui::Icon;

const QUESTIONS: [(&str, &str); 3] = [
    ("separateFryer", "¿Tienen freidora aparte?"),
    ("separateKitchen", "¿Separan la cocina o los utensilios?"),
    ("staffAware", "¿El personal sabía del tema?"),
];

#[derive(Clone, Copy)]
pub struct Answers {
    questions: [RwSignal<Option<bool>>; 3],
    felt_ill: RwSignal<bool>,
    /// Filled in with her earlier review: what is blank now was taken back.
    known: RwSignal<bool>,
}

impl Answers {
    pub fn new() -> Self {
        Answers {
            questions: std::array::from_fn(|_| RwSignal::new(None)),
            felt_ill: RwSignal::new(false),
            known: RwSignal::new(false),
        }
    }

    pub fn any(self) -> bool {
        self.felt_ill.get() || self.questions.iter().any(|q| q.get().is_some())
    }

    /// Shows her earlier review, so saving again does not lose it.
    pub fn fill(self, r: &CommunityReview) {
        let earlier = [r.separate_fryer, r.separate_kitchen, r.staff_aware];
        for (question, answer) in self.questions.into_iter().zip(earlier) {
            question.set(answer);
        }
        self.felt_ill.set(r.felt_ill);
        self.known.set(true);
    }

    /// Adds them to the review. The server keeps the earlier answer of a question that
    /// is not sent, so a blank only goes when she could see what was there.
    pub fn write(self, body: &mut Value) {
        let known = self.known.get_untracked();
        for ((key, _), answer) in QUESTIONS.iter().zip(self.questions) {
            let answer = answer.get_untracked();
            if known || answer.is_some() {
                body[*key] = json!(answer);
            }
        }
        let felt_ill = self.felt_ill.get_untracked();
        if known || felt_ill {
            body["feltIll"] = json!(felt_ill);
        }
    }
}

#[component]
pub fn ReviewQuestions(answers: Answers) -> impl IntoView {
    let felt_ill = answers.felt_ill;
    view! {
        {QUESTIONS.into_iter().zip(answers.questions).map(|((_, label), answer)| view! {
            <div class="question" role="group" aria-label=label>
                <span>{label}</span>
                <span class="yes-no">
                    {[(true, "Sí"), (false, "No")].map(|(value, text)| view! {
                        // A second tap on the same answer takes it back.
                        <button type="button" class="chip" class:active=move || answer.get() == Some(value)
                            aria-pressed=move || (answer.get() == Some(value)).to_string()
                            on:click=move |_| answer.update(|a| *a = (*a != Some(value)).then_some(value))>{text}</button>
                    }).collect_view()}
                </span>
            </div>
        }).collect_view()}
        <label class="check">
            <input type="checkbox" prop:checked=move || felt_ill.get()
                on:change=move |ev| felt_ill.set(event_target_checked(&ev)) />
            "Me sentó mal"
        </label>
        <Show when=move || felt_ill.get()>
            <p class="muted small">"Dejará de salir como opción sin gluten y los demás verán el aviso, sin tu nombre."</p>
        </Show>
    }
}

/// What a review answers: (text, whether it is a warning).
fn answered(r: &CommunityReview) -> Vec<(&'static str, bool)> {
    let pick =
        |answer: Option<bool>, yes, no| answer.map(|a| if a { (yes, false) } else { (no, true) });
    [
        r.felt_ill.then_some(("Le sentó mal", true)),
        pick(r.separate_fryer, "Freidora aparte", "Freidora compartida"),
        pick(
            r.separate_kitchen,
            "Cocina o utensilios separados",
            "Cocina y utensilios compartidos",
        ),
        pick(
            r.staff_aware,
            "El personal sabía del tema",
            "El personal no sabía del tema",
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[component]
pub fn ReviewAnswers(review: CommunityReview) -> impl IntoView {
    let items = answered(&review);
    (!items.is_empty()).then(|| {
        view! {
            <ul class="badges">
                {items.into_iter().map(|(text, warns)| view! {
                    <li class="badge" class:tone-danger=warns class:origin=!warns>{text}</li>
                }).collect_view()}
            </ul>
        }
    })
}

/// What the people who ate there warn about, next to the answer.
#[component]
pub fn ReviewWarnings(counts: RestaurantReportCounts) -> impl IntoView {
    counts
        .warnings()
        .into_iter()
        .map(|text| {
            view! {
                <div class="notice tone-danger">
                    <Icon svg=icons::ALERT />
                    <div class="notice-body"><p><strong>{text}</strong></p></div>
                </div>
            }
        })
        .collect_view()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_only_erases_what_she_could_see() {
        Owner::new().with(|| {
            let answers = Answers::new();
            let mut body = json!({});
            answers.write(&mut body);
            assert_eq!(body, json!({}));
            answers.known.set(true);
            answers.write(&mut body);
            assert_eq!(
                body,
                json!({"separateFryer": null, "separateKitchen": null, "staffAware": null, "feltIll": false})
            );
        });
    }

    #[test]
    fn a_no_is_shown_as_a_warning() {
        let review: CommunityReview = serde_json::from_value(json!({
            "id": "1", "revision": "1", "own": false, "confirmedByMe": false, "note": "",
            "status": "GLUTEN_FREE_OPTIONS", "updatedAt": "", "verifiedAt": null,
            "confirmations": 0, "inherited": false,
            "separateFryer": false, "staffAware": true, "feltIll": true
        }))
        .unwrap();
        assert_eq!(
            answered(&review),
            [
                ("Le sentó mal", true),
                ("Freidora compartida", true),
                ("El personal sabía del tema", false)
            ]
        );
    }
}
