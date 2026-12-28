//! Gluten-free venues of chains whose other venues are not, copied by hand from each
//! chain's own site (December 2026). To be reviewed when a chain opens or closes one.
//!
//! The rest of these chains is never marked: their menus link to these venues from every
//! page, which reads like an offer in all of them.

pub struct Branch {
    /// The venue on OpenStreetMap; empty when it does not have it.
    pub map_id: &'static str,
    pub name: &'static str,
    pub address: &'static str,
    pub town: &'static str,
    pub at: (f64, f64),
    pub url: &'static str,
}

const fn branch(
    map_id: &'static str,
    name: &'static str,
    address: &'static str,
    town: &'static str,
    at: (f64, f64),
    url: &'static str,
) -> Branch {
    Branch {
        map_id,
        name,
        address,
        town,
        at,
        url,
    }
}

const GOIKO: &str = "Goiko Gluten Free";
const GROSSO: &str = "Grosso Napoletano Senza Glutine";

pub const BRANCHES: &[Branch] = &[
    branch(
        "osm_n_3911306110",
        GOIKO,
        "Calle de María de Molina, 20",
        "Madrid",
        (40.43767, -3.68715),
        "https://www.goiko.com/es/glutenfree_madrid/",
    ),
    branch(
        "osm_n_7125925986",
        GOIKO,
        "Passeig de Sant Joan, 58",
        "Barcelona",
        (41.39639, 2.17406),
        "https://www.goiko.com/es/glutenfree_barcelona/",
    ),
    branch(
        "osm_n_11810077433",
        GROSSO,
        "Avenida de la Libertad, 2",
        "Alcorcón",
        (40.34536, -3.81133),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-alcorcon-libertad/",
    ),
    branch(
        "",
        GROSSO,
        "Carrer de València, 234",
        "Barcelona",
        (41.39026, 2.16026),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-barcelona-valencia/",
    ),
    branch(
        "",
        GROSSO,
        "Iparraguirre kalea, 15",
        "Bilbao",
        (43.26516, -2.93552),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-bilbao-iparraguirre/",
    ),
    branch(
        "osm_n_11198137426",
        GROSSO,
        "Estrada dos Baños de Arteixo, 43",
        "A Coruña",
        (43.34721, -8.4251),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-coruna-marineda/",
    ),
    branch(
        "osm_n_10825138767",
        GROSSO,
        "Paseo de la Castellana, 259",
        "Madrid",
        (40.47769, -3.68832),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-madrid-caleido/",
    ),
    branch(
        "osm_n_2937735913",
        GROSSO,
        "Calle de la Cruz, 7",
        "Madrid",
        (40.41604, -3.70098),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-madrid-de-la-cruz/",
    ),
    branch(
        "osm_n_10750453629",
        GROSSO,
        "Calle de Fernando VI, 23",
        "Madrid",
        (40.42478, -3.69556),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-madrid-fernando-vi/",
    ),
    branch(
        "",
        GROSSO,
        "Calle del General Pardiñas, 92",
        "Madrid",
        (40.43342, -3.67785),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-madrid-general-pardinas/",
    ),
    branch(
        "osm_n_3426729484",
        GROSSO,
        "Calle de Santa Engracia, 48",
        "Madrid",
        (40.43399, -3.69807),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-madrid-santa-engracia/",
    ),
    branch(
        "",
        GROSSO,
        "Calle Moreras, 42",
        "Majadahonda",
        (40.45872, -3.86144),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-majadahonda-moreras/",
    ),
    branch(
        "osm_n_13207230302",
        GROSSO,
        "Centro comercial Nueva Condomina",
        "Murcia",
        (37.98484, -1.13273),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-murcia-nueva-condomina/",
    ),
    branch(
        "",
        GROSSO,
        "Carrer de Gràcia, 14",
        "Sabadell",
        (41.54743, 2.10747),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-sabadell-gracia/",
    ),
    branch(
        "",
        GROSSO,
        "Alameda de Hércules, 46",
        "Sevilla",
        (37.39878, -5.9932),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-sevilla-alameda-de-hercules/",
    ),
    branch(
        "osm_n_13610224401",
        GROSSO,
        "Plaça del Xúquer, 16",
        "València",
        (39.47528, -0.35038),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-valencia-plaza-xuquer/",
    ),
    branch(
        "osm_n_2851719965",
        GROSSO,
        "Calle de la Platería, 6",
        "Valladolid",
        (41.65297, -4.72689),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-valladolid-plateria/",
    ),
    branch(
        "",
        GROSSO,
        "Carretera de la Vila, 90",
        "Viladecans",
        (41.30886, 2.02522),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-viladecans-styleoutlet/",
    ),
    branch(
        "osm_n_553288272",
        GROSSO,
        "San Prudentzio kalea, 26",
        "Vitoria-Gasteiz",
        (42.84388, -2.67085),
        "https://www.grossonapoletano.com/restaurantes/senzaglutine-vitoria-san-prudencio/",
    ),
];
