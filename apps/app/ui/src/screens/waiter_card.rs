//! A card to show at the restaurant: what coeliac disease means for the kitchen, in the
//! languages of the usual trips. Its texts are in the app, so it needs no connection.

use leptos::prelude::*;

use crate::icons;
use crate::nav::{use_nav, Route};
use crate::ui::{Header, Icon};

struct Card {
    lang: &'static str,
    name: &'static str,
    title: &'static str,
    what: &'static str,
    please: &'static str,
    steps: [&'static str; 4],
    doubt: &'static str,
}

const CARDS: [Card; 7] = [
    Card {
        lang: "es",
        name: "Español",
        title: "Tengo celiaquía",
        what: "No puedo comer gluten: ni trigo, ni cebada, ni centeno, ni avena normal. Es una enfermedad, no una dieta: hasta una miga me hace daño.",
        please: "Por favor:",
        steps: [
            "Nada con harina, pan rallado, pasta normal, salsa de soja ni salsas espesadas con harina.",
            "Freír en aceite limpio, donde no se hayan frito rebozados.",
            "Plancha, tabla, cuchillos y utensilios limpios.",
            "Mirar la etiqueta de los productos preparados.",
        ],
        doubt: "Si no es posible o hay alguna duda, dígamelo, por favor. Muchas gracias.",
    },
    Card {
        lang: "en",
        name: "English",
        title: "I have coeliac disease",
        what: "I cannot eat gluten: no wheat, barley, rye or regular oats. It is an illness, not a diet: even a crumb harms me.",
        please: "Please:",
        steps: [
            "Nothing with flour, breadcrumbs, regular pasta, soy sauce or sauces thickened with flour.",
            "Fry in clean oil that has not been used for battered or breaded food.",
            "Use a clean grill, chopping board, knives and utensils.",
            "Check the label of any ready-made product.",
        ],
        doubt: "If this is not possible, or you are not sure, please tell me. Thank you very much.",
    },
    Card {
        lang: "fr",
        name: "Français",
        title: "J’ai la maladie cœliaque",
        what: "Je ne peux pas manger de gluten : ni blé, ni orge, ni seigle, ni avoine ordinaire. C’est une maladie, pas un régime : même une miette me fait du mal.",
        please: "S’il vous plaît :",
        steps: [
            "Rien avec de la farine, de la chapelure, des pâtes ordinaires, de la sauce soja ou des sauces liées à la farine.",
            "Frire dans une huile propre, qui n’a pas servi pour des aliments panés ou en beignet.",
            "Utiliser un gril, une planche, des couteaux et des ustensiles propres.",
            "Vérifier l’étiquette des produits préparés.",
        ],
        doubt: "Si ce n’est pas possible ou en cas de doute, dites-le-moi, s’il vous plaît. Merci beaucoup.",
    },
    Card {
        lang: "it",
        name: "Italiano",
        title: "Sono una persona celiaca",
        what: "Non posso mangiare glutine: né frumento, né orzo, né segale, né avena normale. È una malattia, non una dieta: anche una briciola mi fa male.",
        please: "Per favore:",
        steps: [
            "Niente con farina, pangrattato, pasta normale, salsa di soia o salse addensate con farina.",
            "Friggere in olio pulito, non usato per cibi impanati o in pastella.",
            "Usare piastra, tagliere, coltelli e utensili puliti.",
            "Controllare l’etichetta dei prodotti già pronti.",
        ],
        doubt: "Se non è possibile o c’è qualche dubbio, me lo dica, per favore. Grazie mille.",
    },
    Card {
        lang: "de",
        name: "Deutsch",
        title: "Ich habe Zöliakie",
        what: "Ich darf kein Gluten essen: keinen Weizen, keine Gerste, keinen Roggen und keinen normalen Hafer. Es ist eine Krankheit, keine Diät: Schon ein Krümel schadet mir.",
        please: "Bitte:",
        steps: [
            "Nichts mit Mehl, Paniermehl, normalen Nudeln, Sojasauce oder mit Mehl gebundenen Saucen.",
            "In sauberem Öl frittieren, in dem nichts Paniertes frittiert wurde.",
            "Grill, Schneidebrett, Messer und Küchengeräte vorher reinigen.",
            "Bei Fertigprodukten das Etikett prüfen.",
        ],
        doubt: "Wenn das nicht möglich ist oder Sie unsicher sind, sagen Sie es mir bitte. Vielen Dank.",
    },
    Card {
        lang: "pt",
        name: "Português",
        title: "Tenho doença celíaca",
        what: "Não posso comer glúten: nem trigo, nem cevada, nem centeio, nem aveia normal. É uma doença, não uma dieta: até uma migalha me faz mal.",
        please: "Por favor:",
        steps: [
            "Nada com farinha, pão ralado, massa normal, molho de soja ou molhos engrossados com farinha.",
            "Fritar em óleo limpo, que não tenha sido usado para panados.",
            "Usar grelha, tábua, facas e utensílios limpos.",
            "Ver o rótulo dos produtos já preparados.",
        ],
        doubt: "Se não for possível ou houver alguma dúvida, diga-me, por favor. Agradeço muito.",
    },
    Card {
        lang: "ca",
        name: "Català",
        title: "Tinc celiaquia",
        what: "No puc menjar gluten: ni blat, ni ordi, ni sègol, ni civada normal. És una malaltia, no una dieta: fins i tot una engruna em fa mal.",
        please: "Si us plau:",
        steps: [
            "Res amb farina, pa ratllat, pasta normal, salsa de soja ni salses espessides amb farina.",
            "Fregir amb oli net, on no s’hagin fregit arrebossats.",
            "Planxa, taula de tallar, ganivets i estris nets.",
            "Mirar l’etiqueta dels productes preparats.",
        ],
        doubt: "Si no és possible o hi ha cap dubte, digui-m’ho, si us plau. Moltes gràcies.",
    },
];

#[component]
pub fn WaiterCardScreen() -> impl IntoView {
    let shown = RwSignal::new(0usize);
    view! {
        <Header title="Tarjeta para el restaurante".to_string() />
        <section class="stack">
            <p class="muted small">"Enséñasela a quien te atienda o a la cocina. Funciona sin conexión."</p>
            <div class="chips" role="group" aria-label="Idioma">
                {CARDS.iter().enumerate().map(|(i, c)| view! {
                    <button type="button" class="chip" lang=c.lang class:active=move || shown.get() == i
                        aria-pressed=move || (shown.get() == i).to_string()
                        on:click=move |_| shown.set(i)>{c.name}</button>
                }).collect_view()}
            </div>
            {move || {
                let c = &CARDS[shown.get()];
                view! {
                    <article class="card waiter-card" lang=c.lang>
                        <h2>{c.title}</h2>
                        <p><strong>{c.what}</strong></p>
                        <p>{c.please}</p>
                        <ul>{c.steps.iter().map(|s| view! { <li>{*s}</li> }).collect_view()}</ul>
                        <p>{c.doubt}</p>
                    </article>
                }
            }}
        </section>
    }
}

#[component]
pub fn WaiterCardButton() -> impl IntoView {
    let nav = use_nav();
    view! {
        <button class="button ghost" on:click=move |_| nav.push(Route::WaiterCard)>
            <Icon svg=icons::LANGUAGES />"Enseñar tarjeta"
        </button>
    }
}
