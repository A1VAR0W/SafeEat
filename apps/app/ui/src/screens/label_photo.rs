//! Photo of an ingredient list. Two readers give the same thing, a text to check:
//! - ChatGPT through the SafeEat server, for trusted accounts and only while «Leer con
//!   ChatGPT» is on: the screen says that the photo is sent.
//! - Tesseract on the phone (`ocr.js`), for everyone else and whenever the first fails:
//!   the photo never leaves it.
//!
//! A whole reading by ChatGPT is answered at once, «Analizado por ChatGPT» (never as
//! "gluten free"). A reading by the phone, or any text she corrects, goes through the
//! server's rules engine: until she has checked it against the label it may warn, but
//! never gives a favourable answer.
//!
//! When she comes from a barcode, the text she has checked is stored under it with its
//! photo: the next scan answers from the database, without asking ChatGPT again.

use leptos::prelude::*;
use leptos::task::spawn_local;
use safeeat_contracts::{GlutenFinding, GlutenStatus, LabelReading, Meta, Product};
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::api;
use crate::icons;
use crate::nav::{use_nav, use_session, Route};
use crate::ui::{ErrorBox, Header, Icon};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = window, js_name = safeeatOcr, catch)]
    async fn safeeat_ocr(
        file: web_sys::File,
        progress: &js_sys::Function,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = window, js_name = safeeatPhotoJpeg, catch)]
    async fn safeeat_photo_jpeg(file: web_sys::File) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = window, js_name = safeeatOcrStop)]
    fn safeeat_ocr_stop();
}

/// The server's limit for an ingredient text.
const MAX_TEXT: usize = 12000;

pub const OCR_WARNING: &str = "El reconocimiento automático de texto puede cometer errores. Comprueba siempre el etiquetado original.";

/// What a reader writes where it could not read.
const GAP: &str = "[ilegible]";
/// Her choice between the two readers, kept on the phone ("off" = only on the phone).
const AI_KEY: &str = "safeeat.label-ai";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

#[derive(Deserialize)]
struct Reading {
    text: String,
    confidence: f64,
}

/// How well the photo was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Legibility {
    /// Almost nothing readable: she must take another photo or type the list.
    Illegible,
    /// Readable, but with doubts: she has to correct it.
    Doubtful,
    Good,
}

/// Tesseract's mean word confidence (0–100) and how much text came out.
pub fn legibility(text: &str, confidence: f64) -> Legibility {
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    let words = text
        .split_whitespace()
        .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 3)
        .count();
    if letters < 12 || words < 2 || confidence < 40.0 {
        Legibility::Illegible
    } else if confidence < 70.0 {
        Legibility::Doubtful
    } else {
        Legibility::Good
    }
}

/// The same three levels for a reading by ChatGPT, which gives no confidence.
pub fn ai_legibility(readable: bool, complete: bool) -> Legibility {
    match (readable, complete) {
        (false, _) => Legibility::Illegible,
        (true, false) => Legibility::Doubtful,
        (true, true) => Legibility::Good,
    }
}

/// The answer after a reading by ChatGPT: a tone, a title and what it is based on. Amber
/// and red only for something seen on the label; finding nothing is blue ("information"),
/// never green, and what could not be read or recognised is neutral.
pub fn first_answer(r: &LabelReading) -> (&'static str, String, String) {
    let words = r.gluten_words.join(", ");
    // The ingredients of one group of the analysis, to name them.
    let named = |title: &str| {
        crate::verdict::ingredient_groups(&r.assessment.items)
            .into_iter()
            .find(|g| g.title == title)
            .map(|g| {
                g.items
                    .into_iter()
                    .map(|(text, _)| text)
                    .collect::<Vec<_>>()
            })
            .filter(|names| !names.is_empty())
            .map(|names| names.join(", "))
    };
    match (r.assessment.status, r.assessment.finding) {
        (GlutenStatus::ContainsGluten, _) => (
            "tone-danger",
            "Contiene gluten".into(),
            if words.is_empty() {
                "La etiqueta declara gluten entre los ingredientes.".into()
            } else {
                format!("En la etiqueta se lee: {words}.")
            },
        ),
        (GlutenStatus::MayContainTraces, _) => (
            "tone-caution",
            "Puede contener trazas de gluten".into(),
            "La etiqueta avisa de posibles trazas.".into(),
        ),
        _ if !words.is_empty() => (
            "tone-caution",
            "Revisa estas palabras".into(),
            format!("Pueden indicar gluten: {words}."),
        ),
        _ if !r.complete => (
            "tone-unknown",
            "No se ve la etiqueta entera".into(),
            "En lo que se lee no hay gluten, pero falta una parte. Haz otra foto con toda la lista.".into(),
        ),
        // Oats, «harina de tr1go»: the claim on the label does not hide them.
        (GlutenStatus::GlutenFree, _) => match named("Requieren atención") {
            Some(names) => (
                "tone-unknown",
                "Dice «sin gluten», pero hay dudas".into(),
                format!("Comprueba en la etiqueta: {names}."),
            ),
            None => (
                "tone-info",
                "La etiqueta dice «sin gluten»".into(),
                "Y no se ha encontrado gluten en los ingredientes.".into(),
            ),
        },
        // A photo cut right after the list looks whole to the model.
        (_, Some(GlutenFinding::NoGlutenIdentified)) => (
            "tone-info",
            "No se ha encontrado gluten".into(),
            "En los ingredientes de la foto. Mira también si el envase avisa de trazas.".into(),
        ),
        _ => (
            "tone-unknown",
            "No se ha encontrado gluten, pero hay dudas".into(),
            match named("Requieren atención").or_else(|| named("No reconocidos")) {
                Some(names) => format!("No sabemos si lleva gluten: {names}."),
                None => "No hemos podido analizar toda la lista.".into(),
            },
        ),
    }
}

/// One paragraph: words split across lines ("tri-\ngo") joined, lines and spaces
/// collapsed. Nothing else changes: what was read is what she checks.
pub fn clean_text(raw: &str) -> String {
    let mut joined = String::with_capacity(raw.len());
    let mut lines = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .peekable();
    while let Some(line) = lines.next() {
        let next_starts_lower = lines
            .peek()
            .and_then(|n| n.chars().next())
            .is_some_and(char::is_lowercase);
        let ends_in_letter_hyphen =
            line.ends_with('-') && line.chars().rev().nth(1).is_some_and(char::is_alphabetic);
        if ends_in_letter_hyphen && next_starts_lower {
            joined.push_str(&line[..line.len() - 1]);
        } else {
            joined.push_str(line);
            joined.push(' ');
        }
    }
    let text = joined.split_whitespace().collect::<Vec<_>>().join(" ");
    text.chars().take(MAX_TEXT).collect()
}

/// She may say the text matches the label only once it can be read, or after
/// correcting it herself.
pub fn can_confirm(legibility: Option<Legibility>, edited: bool, text: &str) -> bool {
    text.trim().chars().count() >= 3
        && !text.to_lowercase().contains(GAP)
        && (edited || legibility.is_some_and(|l| l != Legibility::Illegible))
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Idle,
    Preparing,
    Reading(u8),
    /// ChatGPT is reading it.
    Asking,
}

/// `None` when ChatGPT cannot read it (no connection, plan limit, busy...).
async fn ask_chatgpt(file: web_sys::File) -> Option<LabelReading> {
    let photo = safeeat_photo_jpeg(file).await.ok()?.as_string()?;
    let body = json!({ "imageBase64": photo });
    match api::send::<LabelReading>("POST", "/products/read-label", Some(body)).await {
        Ok(reading) => Some(reading),
        Err(failure) => {
            web_sys::console::warn_1(&format!("read-label: {}", failure.message).into());
            None
        }
    }
}

/// Stores the checked label under its barcode and gives the product as the next scan
/// will show it.
async fn store_product(
    code: &str,
    name: &str,
    text: &str,
    photo: web_sys::File,
) -> Result<Product, api::Failure> {
    let image = safeeat_photo_jpeg(photo)
        .await
        .ok()
        .and_then(|v| v.as_string());
    let Some(image) = image else {
        return Err(api::Failure::local(
            "No se ha podido preparar la foto. Prueba con otra o desmarca «Guardar el producto».",
        ));
    };
    // A name that starts like this gives way to a better one (see the server).
    let name = if name.is_empty() {
        format!("Producto {code}")
    } else {
        name.to_string()
    };
    let body = json!({ "name": name, "ingredients": text, "imageBase64": image });
    let path = format!("/products/{code}/ingredients-photo");
    api::send("POST", &path, Some(body)).await
}

#[component]
pub fn LabelPhotoScreen(barcode: Option<String>) -> impl IntoView {
    let barcode = StoredValue::new(barcode);
    let has_barcode = barcode.with_value(Option::is_some);
    // Kept to store it with the product, only if she wants to.
    let photo = StoredValue::new_local(None::<web_sys::File>);
    let keep = RwSignal::new(true);
    let nav = use_nav();
    let session = use_session();
    let step = RwSignal::new(Step::Idle);
    let preview = RwSignal::new(None::<String>);
    let text = RwSignal::new(String::new());
    let read_quality = RwSignal::new(None::<Legibility>);
    let edited = RwSignal::new(false);
    let typing = RwSignal::new(false);
    let reviewed = RwSignal::new(false);
    let name = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let sending = RwSignal::new(false);
    let answer = RwSignal::new(None::<(&'static str, String, String)>);
    // ChatGPT did not answer and the phone read the photo instead.
    let fell_back = RwSignal::new(false);
    let offered = RwSignal::new(false);
    // What the screen said when she opened the camera: the only thing `read` goes by,
    // even if the offer of ChatGPT arrives while she takes the photo.
    let agreed = StoredValue::new(false);
    let ai_on = RwSignal::new(
        storage()
            .and_then(|s| s.get_item(AI_KEY).ok().flatten())
            .as_deref()
            != Some("off"),
    );
    // Only trusted accounts can use it: the server reads with one ChatGPT login.
    let trusted = move || {
        session
            .0
            .with(|u| u.as_ref().is_some_and(|u| u.is_trusted()))
    };
    let can_ask = move || offered.get() && trusted();
    spawn_local(async move {
        if let Ok(meta) = api::get::<Meta>("/meta").await {
            offered.try_set(meta.label_reader);
        }
    });

    on_cleanup(move || {
        if let Some(url) = preview.try_get_untracked().flatten() {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
        safeeat_ocr_stop();
    });

    let read = move |file: web_sys::File| {
        if let Some(old) = preview.get_untracked() {
            let _ = web_sys::Url::revoke_object_url(&old);
        }
        photo.set_value(Some(file.clone()));
        preview.set(web_sys::Url::create_object_url_with_blob(&file).ok());
        error.set(None);
        // Nothing of the previous photo stays on screen: neither its text nor her
        // confirmation may count for this one.
        typing.set(false);
        text.set(String::new());
        read_quality.set(None);
        reviewed.set(false);
        edited.set(false);
        answer.set(None);
        fell_back.set(false);
        let ask = agreed.get_value();
        step.set(if ask { Step::Asking } else { Step::Preparing });
        let progress = Closure::<dyn FnMut(String, f64)>::new(move |phase: String, p: f64| {
            let next = if phase == "read" {
                Step::Reading((p.clamp(0.0, 1.0) * 100.0).round() as u8)
            } else {
                Step::Preparing
            };
            step.try_set(next);
        });
        spawn_local(async move {
            if ask {
                if let Some(reading) = ask_chatgpt(file.clone()).await {
                    step.try_set(Step::Idle);
                    let quality = ai_legibility(reading.readable, reading.complete);
                    read_quality.try_set(Some(quality));
                    // An unreadable photo has no first answer.
                    if quality != Legibility::Illegible {
                        answer.try_set(Some(first_answer(&reading)));
                    }
                    text.try_set(clean_text(&reading.text));
                    typing.try_set(true);
                    return;
                }
                // She left while ChatGPT was reading: the phone has nothing to read for.
                if step.try_get_untracked().is_none() {
                    return;
                }
                fell_back.try_set(true);
                step.try_set(Step::Preparing);
            }
            let result = safeeat_ocr(file, progress.as_ref().unchecked_ref()).await;
            drop(progress);
            step.try_set(Step::Idle);
            let reading = result
                .ok()
                .and_then(|v| serde_wasm_bindgen::from_value::<Reading>(v).ok());
            match reading {
                Some(r) => {
                    let cleaned = clean_text(&r.text);
                    read_quality.try_set(Some(legibility(&cleaned, r.confidence)));
                    text.try_set(cleaned);
                    typing.try_set(true);
                }
                None => {
                    read_quality.try_set(None);
                    error.try_set(Some(
                        "No se ha podido leer la foto. Prueba con otra o escribe los ingredientes."
                            .into(),
                    ));
                }
            }
        });
    };
    let on_pick = move |ev: leptos::ev::Event| {
        let input = event_target::<web_sys::HtmlInputElement>(&ev);
        let file = input.files().and_then(|f| f.get(0));
        // The same photo can be chosen again.
        input.set_value("");
        if let Some(file) = file {
            read(file);
        }
    };

    let confirmable = move || can_confirm(read_quality.get(), edited.get(), &text.get());
    // Only what she has compared with the label is stored for the next time.
    let storing = move || {
        has_barcode
            && keep.get()
            && reviewed.get()
            && confirmable()
            && photo.with_value(Option::is_some)
    };
    let analyze = move || {
        let body_text = text.get_untracked().trim().to_string();
        if body_text.chars().count() < 3 || sending.get_untracked() {
            return;
        }
        let checked = reviewed.get_untracked() && confirmable();
        let product_name = name.get_untracked().trim().to_string();
        let store = storing()
            .then(|| barcode.get_value().zip(photo.get_value()))
            .flatten();
        sending.set(true);
        error.set(None);
        spawn_local(async move {
            let result = match store {
                Some((code, file)) => store_product(&code, &product_name, &body_text, file).await,
                None => {
                    let mut body = json!({ "text": body_text, "reviewed": checked });
                    if !product_name.is_empty() {
                        body["name"] = json!(product_name);
                    }
                    api::send::<Product>("POST", "/products/analyze-text", Some(body)).await
                }
            };
            if sending.try_get_untracked().is_none() {
                return; // she has left this screen: do not take her to the result
            }
            sending.try_set(false);
            match result {
                Ok(p) => nav.push(Route::Product(p.id)),
                Err(e) => {
                    error.try_set(Some(e.message));
                }
            }
        });
    };

    let busy = move || step.get() != Step::Idle || sending.get();
    let on_open = move |_| agreed.set_value(can_ask() && ai_on.get_untracked());

    let on_phone = if has_barcode {
        "El texto se lee en tu móvil: la foto solo se envía si guardas el producto."
    } else {
        "El texto se lee en tu móvil: la foto no se envía a ningún sitio."
    };

    let with_chatgpt = if has_barcode {
        "La foto se envía a ChatGPT (OpenAI). SafeEat solo la conserva si guardas el producto."
    } else {
        "La foto se envía a ChatGPT (OpenAI). SafeEat no la guarda."
    };

    view! {
        <Header title="Foto de ingredientes".to_string() />
        <section class="stack">
            <p class="muted">
                "Haz una foto solo de la lista de ingredientes, recta y con buena luz. "
                {move || (!can_ask()).then_some(on_phone)}
            </p>
            <Show when=can_ask>
                <label class="check">
                    <input
                        type="checkbox"
                        disabled=busy
                        prop:checked=move || ai_on.get()
                        on:change=move |ev| {
                            let on = event_target_checked(&ev);
                            ai_on.set(on);
                            if let Some(s) = storage() {
                                let _ = s.set_item(AI_KEY, if on { "on" } else { "off" });
                            }
                        }
                    />
                    <span>
                        "Leer con ChatGPT (más preciso)"
                        <span class="muted small check-hint">
                            {move || if ai_on.get() {
                                with_chatgpt
                            } else {
                                on_phone
                            }}
                        </span>
                    </span>
                </label>
            </Show>
            <div class="photo-picks">
                <label class="button" class:disabled=busy>
                    <Icon svg=icons::CAMERA />
                    "Hacer foto"
                    <input
                        class="visually-hidden"
                        type="file"
                        accept="image/*"
                        capture="environment"
                        disabled=busy
                        on:click=on_open
                        on:change=on_pick
                    />
                </label>
                <label class="button ghost" class:disabled=busy>
                    <Icon svg=icons::IMAGE />
                    "Galería"
                    <input
                        class="visually-hidden"
                        type="file"
                        accept="image/*"
                        disabled=busy
                        on:click=on_open
                        on:change=on_pick
                    />
                </label>
            </div>
            {move || preview.get().map(|src| view! {
                <img class="photo-preview" src=src alt="Foto elegida de la lista de ingredientes" />
            })}
            {move || match step.get() {
                Step::Idle => ().into_any(),
                Step::Preparing => view! {
                    <div class="ocr-progress" role="status">
                        <span>"Preparando el lector de texto…"</span>
                        <progress aria-label="Preparando el lector de texto"></progress>
                    </div>
                }.into_any(),
                Step::Asking => view! {
                    <div class="ocr-progress" role="status">
                        <span>"ChatGPT está leyendo la etiqueta… Suele tardar unos 10 segundos."</span>
                        <progress aria-label="Leyendo la etiqueta"></progress>
                    </div>
                }.into_any(),
                Step::Reading(p) => view! {
                    <div class="ocr-progress" role="status">
                        <span>{format!("Leyendo el texto… {p} %")}</span>
                        <progress max="100" value=p.to_string() aria-label="Progreso de la lectura"></progress>
                    </div>
                }.into_any(),
            }}
            {move || error.get().map(|m| view! { <ErrorBox message=m /> })}

            <Show
                when=move || typing.get()
                fallback=move || view! {
                    <button class="button ghost small" disabled=busy on:click=move |_| typing.set(true)>
                        "Prefiero escribir los ingredientes"
                    </button>
                }
            >
                // Out of date as soon as she corrects the text.
                {move || answer.get().filter(|_| !edited.get()).map(|(tone, title, detail)| view! {
                    <section class=format!("verdict {tone}") aria-live="polite">
                        <span class="verdict-icon" inner_html=match tone {
                            "tone-info" => icons::SPARKLES,
                            "tone-unknown" => icons::HELP,
                            _ => icons::ALERT,
                        }></span>
                        <div class="verdict-body">
                            <p class="verdict-brief">"Analizado por ChatGPT"</p>
                            <p class="verdict-text">{title}</p>
                            <p class="verdict-brief">{detail}</p>
                        </div>
                    </section>
                    <p class="muted small">"ChatGPT puede equivocarse: échale un ojo a la etiqueta."</p>
                })}
                <Show when=move || fell_back.get()>
                    <p class="muted small" role="status">"ChatGPT no ha respondido: el texto se ha leído en tu móvil."</p>
                </Show>
                <Show when=move || answer.get().is_none()>
                    <p class="muted small" role="note">{OCR_WARNING}</p>
                </Show>
                {move || match read_quality.get() {
                    Some(Legibility::Illegible) if !edited.get() => view! {
                        <div class="notice tone-danger" role="alert">
                            <Icon svg=icons::ALERT />
                            <div class="notice-body">
                                <p><strong>"Apenas se ha podido leer la foto"</strong></p>
                                <p>"Haz otra más cerca, recta y con más luz, o escribe tú los ingredientes."</p>
                            </div>
                        </div>
                    }.into_any(),
                    Some(Legibility::Doubtful) if !edited.get() && answer.get().is_none() => view! {
                        <div class="notice tone-caution" role="status">
                            <Icon svg=icons::HELP />
                            <div class="notice-body">
                                <p>"Parte del texto se ha leído con dudas. Corrige lo que no coincida con la etiqueta."</p>
                            </div>
                        </div>
                    }.into_any(),
                    _ => ().into_any(),
                }}
                <details class="card fold" prop:open=move || answer.get().is_none() || edited.get()>
                <summary class="card-title">
                    {if has_barcode { "Comprobar el texto y guardar el producto" } else { "Texto de la etiqueta" }}
                </summary>
                <form class="form-row" on:submit=move |ev| { ev.prevent_default(); analyze(); }>
                    <label class="label" for="ocr-text">"Ingredientes (puedes corregirlos)"</label>
                    <textarea
                        id="ocr-text"
                        class="input ocr-text"
                        maxlength=MAX_TEXT.to_string()
                        autocapitalize="sentences"
                        placeholder="Ingredientes: harina de arroz, azúcar…"
                        prop:value=move || text.get()
                        on:input=move |ev| {
                            text.set(event_target_value(&ev));
                            edited.set(true);
                            // What she confirmed was the text before this change.
                            reviewed.set(false);
                        }
                    ></textarea>
                    <Show when=move || has_barcode>
                    <label class="label" for="ocr-name">"Nombre del producto (opcional)"</label>
                    <input
                        id="ocr-name"
                        class="input"
                        maxlength="160"
                        autocomplete="off"
                        prop:value=move || name.get()
                        on:input=move |ev| name.set(event_target_value(&ev))
                    />
                    </Show>
                    <label class="check">
                        <input
                            type="checkbox"
                            disabled=move || !confirmable() || busy()
                            prop:checked=move || reviewed.get() && confirmable()
                            on:change=move |ev| reviewed.set(event_target_checked(&ev))
                        />
                        "He comparado el texto con la etiqueta y está completo"
                    </label>
                    <Show when=move || answer.get().is_none() && !(reviewed.get() && confirmable())>
                        <p class="muted small">
                            "Sin esa comprobación, SafeEat no dará un resultado favorable: la lectura puede haberse saltado palabras."
                        </p>
                    </Show>
                    <Show when=move || has_barcode>
                        <label class="check">
                            <input
                                type="checkbox"
                                disabled=busy
                                prop:checked=move || keep.get()
                                on:change=move |ev| keep.set(event_target_checked(&ev))
                            />
                            <span>
                                "Guardar el producto para la próxima vez"
                                <span class="muted small check-hint">
                                    "Saldrá al escanear su código, sin otra foto. Se guarda cuando has comparado el texto; otros usuarios podrán ver la foto, el nombre y el texto."
                                </span>
                            </span>
                        </label>
                    </Show>
                    <Show
                        when=move || session.0.with(Option::is_some)
                        fallback=move || view! {
                            <p class="muted small">"Inicia sesión para analizar el texto."</p>
                            <button type="button" class="button" on:click=move |_| nav.push(Route::Login)>"Iniciar sesión"</button>
                        }
                    >
                        <button
                            class="button"
                            type="submit"
                            disabled=move || busy() || text.with(|t| t.trim().chars().count() < 3)
                                // ChatGPT's answer stands until she checks or corrects the text.
                                || (answer.get().is_some() && !edited.get() && !reviewed.get())
                        >
                            {move || if sending.get() {
                                "Analizando…"
                            } else if storing() {
                                "Analizar y guardar"
                            } else {
                                "Analizar ingredientes"
                            }}
                        </button>
                    </Show>
                </form>
                </details>
            </Show>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_split_word_is_joined_and_lines_collapse() {
        assert_eq!(
            clean_text("Ingredientes: harina de tri-\ngo, azúcar,\n\n  sal.\n"),
            "Ingredientes: harina de trigo, azúcar, sal."
        );
        // A hyphen before a capital or a number is kept as it is.
        assert_eq!(clean_text("E-\n471"), "E- 471");
        assert_eq!(clean_text("Agua-\nSal"), "Agua- Sal");
    }

    #[test]
    fn a_long_text_is_cut_to_the_server_limit() {
        assert_eq!(clean_text(&"a ".repeat(20000)).chars().count(), MAX_TEXT);
    }

    #[test]
    fn noise_is_illegible() {
        assert_eq!(legibility("~ | ;; ..", 80.0), Legibility::Illegible);
        assert_eq!(
            legibility("Ingredientes: harina, sal", 20.0),
            Legibility::Illegible
        );
        assert_eq!(
            legibility("Ingredientes: harina, sal", 55.0),
            Legibility::Doubtful
        );
        assert_eq!(
            legibility("Ingredientes: harina, sal", 88.0),
            Legibility::Good
        );
    }

    fn reading(status: &str, finding: &str, words: &[&str], complete: bool) -> LabelReading {
        serde_json::from_value(json!({
            "readable": true, "complete": complete, "text": "x", "glutenWords": words,
            "assessment": {
                "status": status, "finding": finding, "confidence": 0.0, "reasons": [],
                "evidence": [], "engineVersion": "t"
            }
        }))
        .unwrap()
    }

    #[test]
    fn chatgpt_warns_only_about_what_it_has_seen() {
        let none = "NO_GLUTEN_IDENTIFIED";
        let (tone, _, detail) = first_answer(&reading(
            "CONTAINS_GLUTEN",
            "DECLARED_GLUTEN",
            &["trigo"],
            true,
        ));
        assert_eq!(tone, "tone-danger");
        assert!(detail.contains("trigo"));
        // The model sees gluten and the rules do not: she is told to look.
        assert_eq!(
            first_answer(&reading("UNKNOWN", none, &["frumento"], true)).0,
            "tone-caution"
        );
        // Nothing found in a whole label: information, neither a warning nor a green light.
        for status in ["UNKNOWN", "GLUTEN_FREE"] {
            assert_eq!(
                first_answer(&reading(status, none, &[], true)).0,
                "tone-info"
            );
        }
        let mut oats = reading("GLUTEN_FREE", none, &[], true);
        oats.assessment.items =
            serde_json::from_value(json!([{ "text": "avena", "class": "OATS" }])).unwrap();
        let (tone, _, detail) = first_answer(&oats);
        assert_eq!(tone, "tone-unknown");
        assert!(detail.contains("avena"));
        // Half a label, or ingredients the rules do not know, reassure nothing.
        assert_eq!(
            first_answer(&reading("GLUTEN_FREE", none, &[], false)).0,
            "tone-unknown"
        );
        for finding in ["AMBIGUOUS_INGREDIENT", "INSUFFICIENT_INFORMATION"] {
            assert_eq!(
                first_answer(&reading("UNKNOWN", finding, &[], true)).0,
                "tone-unknown"
            );
        }
    }

    #[test]
    fn a_text_with_gaps_cannot_be_confirmed() {
        assert_eq!(ai_legibility(true, false), Legibility::Doubtful);
        assert_eq!(ai_legibility(false, true), Legibility::Illegible);
        let gap = "Arroz, [ilegible], sal";
        assert!(!can_confirm(Some(Legibility::Good), false, gap));
        assert!(!can_confirm(Some(Legibility::Doubtful), true, gap));
    }

    #[test]
    fn an_illegible_reading_cannot_be_confirmed_unless_corrected() {
        assert!(!can_confirm(Some(Legibility::Illegible), false, "xx yy zz"));
        assert!(can_confirm(Some(Legibility::Illegible), true, "Arroz, sal"));
        assert!(can_confirm(Some(Legibility::Doubtful), false, "Arroz, sal"));
        assert!(!can_confirm(Some(Legibility::Good), true, "  "));
        // Typed by her without a photo.
        assert!(can_confirm(None, true, "Arroz, sal"));
        assert!(!can_confirm(None, false, "Arroz, sal"));
    }
}
