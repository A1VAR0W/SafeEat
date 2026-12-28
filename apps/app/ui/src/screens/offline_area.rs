//! The map without connection: the button that saves what is on screen, and going to
//! the saved copy and back (`public/offline-map.js` keeps it on the phone).

use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::prelude::*;

use crate::api;
use crate::icons;
use crate::ui::Icon;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = seMap, js_name = goOffline)]
    async fn map_go_offline() -> JsValue;
    #[wasm_bindgen(js_namespace = seMap, js_name = goOnline)]
    pub fn map_go_online();
    #[wasm_bindgen(js_namespace = seMap, js_name = saveArea, catch)]
    async fn map_save_area(places: &str, on_progress: &JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = seOffline, js_name = keepKnown, catch)]
    async fn keep_known(json: &str) -> Result<JsValue, JsValue>;
}

/// Keeps the places with gluten-free options for a day without connection.
pub async fn remember_known(json: &str) {
    // Without room on the phone only the copy is lost.
    let _ = keep_known(json).await;
}

/// Shows the copy on the phone. When the area was saved (0: only the places with
/// options), or None without a copy.
pub async fn go_offline() -> Option<f64> {
    map_go_offline().await.as_f64()
}

/// The panel's status line without connection.
pub fn offline_status(at: f64) -> String {
    if at > 0.0 {
        format!(
            "Sin conexión: zona guardada el {}",
            crate::offline::saved_on(at)
        )
    } else {
        "Sin conexión: solo los sitios con opciones sin gluten".into()
    }
}

#[derive(Clone, PartialEq)]
enum Step {
    Closed,
    Ask,
    Saving(u32),
    Done,
    Failed(&'static str),
}

/// `view` gives the box on screen: `[south, west, north, east]`.
#[component]
pub fn SaveArea(#[prop(into)] view: Callback<(), Option<[f64; 4]>>) -> impl IntoView {
    let step = RwSignal::new(Step::Closed);
    let save = move |_| {
        let Some([south, west, north, east]) = view.run(()) else {
            step.set(Step::Failed("Espera a que se cargue el mapa."));
            return;
        };
        step.set(Step::Saving(0));
        spawn_local(async move {
            let path = format!(
                "/restaurants/area?south={south:.4}&west={west:.4}&north={north:.4}&east={east:.4}&spread=true"
            );
            let places = match api::get::<serde_json::Value>(&path).await {
                Ok(found) => found["items"].to_string(),
                Err(f) if f.status == 400 => return step.set(Step::Failed(TOO_BIG)),
                Err(_) => return step.set(Step::Failed(NO_CONNECTION)),
            };
            let progress = Closure::<dyn FnMut(u32)>::new(move |percent| {
                step.set(Step::Saving(percent));
            });
            let result = map_save_area(&places, progress.as_ref()).await;
            step.set(match result.map_err(|e| js_sys::Error::from(e).message()) {
                Ok(_) => Step::Done,
                Err(why) if why == "too-big" => Step::Failed(TOO_BIG),
                Err(_) => Step::Failed(NO_CONNECTION),
            });
        });
    };
    let close = move |_| step.set(Step::Closed);
    view! {
        <button class="icon-button raised" aria-label="Guardar esta zona para verla sin conexión"
            on:click=move |_| step.update(|s| if !matches!(s, Step::Saving(_)) { *s = Step::Ask })>
            <Icon svg=icons::DOWNLOAD />
        </button>
        <Show when=move || step.get() != Step::Closed>
            <div class="save-area raised" role="dialog" aria-label="Guardar esta zona">
                {move || match step.get() {
                    Step::Closed => ().into_any(),
                    Step::Ask => view! {
                        <p><strong>"¿Guardar esta zona para verla sin conexión?"</strong></p>
                        <p class="muted small">"Se guarda el mapa que ves con sus restaurantes. Sustituye a la zona que tuvieras."</p>
                        <div class="two">
                            <button class="button ghost small" on:click=close>"Cancelar"</button>
                            <button class="button small" on:click=save>"Guardar"</button>
                        </div>
                    }.into_any(),
                    Step::Saving(percent) => view! {
                        <p role="status">{format!("Guardando la zona… {percent} %")}</p>
                        <progress max="100" value=percent></progress>
                    }.into_any(),
                    Step::Done => view! {
                        <p role="status"><strong>"Zona guardada en este móvil."</strong></p>
                        <button class="button small" on:click=close>"Vale"</button>
                    }.into_any(),
                    Step::Failed(why) => view! {
                        <p role="alert">{why}</p>
                        <button class="button small" on:click=close>"Vale"</button>
                    }.into_any(),
                }}
            </div>
        </Show>
    }
}

const TOO_BIG: &str = "La zona es demasiado grande. Acerca un poco el mapa y prueba otra vez.";
const NO_CONNECTION: &str =
    "No se ha podido guardar. Comprueba la conexión y el espacio libre del móvil.";
