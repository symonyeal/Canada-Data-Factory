//! Declarative dataset descriptions.
//!
//! A dataset may be retrieved only when it is free of charge, needs no key and has a terms review date. The
//! registry owns the allowed hosts, so transport refuses any other destination, including a redirect.
use crate::{Error, R};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::OnceLock};

pub const DAY: f64 = 86_400.0;

#[derive(Debug, Clone)]
pub struct Dataset {
    pub id: String,
    pub title: String,
    pub title_fr: String,
    pub publisher: String,
    pub hosts: Vec<String>,
    pub protocol: String,
    pub terms: String,
    pub licence: String,
    /// Terms review date; empty blocks automated retrieval.
    pub reviewed: String,
    /// Seconds a fetched response stays fresh.
    pub max_age: f64,
    pub aliases: Vec<String>,
    /// Only "free" is ever executed.
    pub billing: String,
    pub notes: String,
    pub filters: Vec<String>,
}

impl Dataset {
    /// Every field, in declaration order, as `canada describe` prints it.
    pub fn json(&self) -> Value {
        json!({"id": self.id, "title": self.title, "title_fr": self.title_fr, "publisher": self.publisher,
               "hosts": self.hosts, "protocol": self.protocol, "terms": self.terms, "licence": self.licence,
               "reviewed": self.reviewed, "max_age": self.max_age as i64, "aliases": self.aliases,
               "billing": self.billing, "notes": self.notes, "filters": self.filters})
    }
}

const OGL: &str = "Open Government Licence - Canada";
const OGL_URL: &str = "https://open.canada.ca/en/open-government-licence-canada";
const BOC_TERMS: &str = "https://www.bankofcanada.ca/terms/";
const STATCAN_TERMS: &str = "https://www.statcan.gc.ca/en/terms-conditions/open-licence";
const STATCAN_LICENCE: &str = "Statistics Canada Open Licence";
const REVIEWED: &str = "2026-12-16";

/// CKAN portals share one protocol; each keeps its own terms and host: (key, host, path prefix, publisher, terms).
pub const PORTALS: [(&str, &str, &str, &str, &str); 6] = [
    (
        "federal",
        "open.canada.ca",
        "/data",
        "Government of Canada",
        OGL_URL,
    ),
    (
        "ontario",
        "data.ontario.ca",
        "",
        "Province of Ontario",
        "https://www.ontario.ca/page/open-government-licence-ontario",
    ),
    (
        "alberta",
        "open.alberta.ca",
        "",
        "Province of Alberta",
        "https://open.alberta.ca/licence",
    ),
    (
        "bc",
        "catalogue.data.gov.bc.ca",
        "",
        "Province of British Columbia",
        "https://www2.gov.bc.ca/gov/content/data/open-data/open-government-licence-bc",
    ),
    (
        "quebec",
        "www.donneesquebec.ca",
        "/recherche",
        "Gouvernement du Québec",
        "https://www.donneesquebec.ca/licence/",
    ),
    (
        "toronto",
        "ckan0.cf.opendata.inter.prod-toronto.ca",
        "",
        "City of Toronto",
        "https://open.toronto.ca/open-data-license/",
    ),
];

#[allow(clippy::too_many_arguments)]
fn d(
    id: &str,
    title: &str,
    title_fr: &str,
    publisher: &str,
    host: &str,
    protocol: &str,
    terms: &str,
    licence: &str,
    max_age: f64,
    aliases: &[&str],
    notes: &str,
    filters: &[&str],
) -> Dataset {
    let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect();
    Dataset {
        id: id.into(),
        title: title.into(),
        title_fr: title_fr.into(),
        publisher: publisher.into(),
        hosts: vec![host.into()],
        protocol: protocol.into(),
        terms: terms.into(),
        licence: licence.into(),
        reviewed: REVIEWED.into(),
        max_age,
        aliases: v(aliases),
        billing: "free".into(),
        notes: notes.into(),
        filters: v(filters),
    }
}

/// All datasets in registry order: the named sources, then one per CKAN portal.
pub fn all() -> &'static [Dataset] {
    static D: OnceLock<Vec<Dataset>> = OnceLock::new();
    D.get_or_init(|| {
        let series = ["series", "start", "end"];
        let mut v = vec![
            d(
                "boc.valet",
                "Bank of Canada Valet series",
                "Séries Valet de la Banque du Canada",
                "Bank of Canada",
                "www.bankofcanada.ca",
                "valet",
                BOC_TERMS,
                "Bank of Canada terms of use",
                DAY,
                &[
                    "exchange rates",
                    "taux de change",
                    "interest rates",
                    "taux d'intérêt",
                    "fx",
                    "boc.fx",
                    "commodity prices",
                    "inflation",
                    "cpi",
                ],
                "",
                &series,
            ),
            d(
                "statcan.vector",
                "Statistics Canada vectors (WDS)",
                "Vecteurs de Statistique Canada (SWD)",
                "Statistics Canada",
                "www150.statcan.gc.ca",
                "wds",
                STATCAN_TERMS,
                STATCAN_LICENCE,
                DAY,
                &["statcan", "statistique canada", "wds", "vector", "vecteur"],
                "WDS documents a 25 requests/second per-IP ceiling and 409 during table updates.",
                &series,
            ),
            d(
                "statcan.cube",
                "Statistics Canada tables (WDS and SDMX)",
                "Tableaux de Statistique Canada",
                "Statistics Canada",
                "www150.statcan.gc.ca",
                "wds",
                STATCAN_TERMS,
                STATCAN_LICENCE,
                DAY,
                &["cube", "table", "tableau", "sdmx"],
                "",
                &[],
            ),
            d(
                "hc.recalls",
                "Recalls and safety alerts",
                "Rappels et avis de sécurité",
                "Health Canada",
                "recalls-rappels.canada.ca",
                "http",
                "https://recalls-rappels.canada.ca/en/terms-and-conditions",
                OGL,
                DAY,
                &["recall", "rappel", "safety alert", "avis de sécurité"],
                "",
                &[],
            ),
            d(
                "hc.dpd",
                "Drug Product Database",
                "Base de données sur les produits pharmaceutiques",
                "Health Canada",
                "health-products.canada.ca",
                "http",
                "https://health-products.canada.ca/api/documentation/dpd-documentation-en.html",
                OGL,
                7.0 * DAY,
                &["drug", "médicament", "din", "dpd", "bdpp"],
                "",
                &[],
            ),
            d(
                "hc.cnf",
                "Canadian Nutrient File",
                "Fichier canadien sur les éléments nutritifs",
                "Health Canada",
                "food-nutrition.canada.ca",
                "http",
                "https://food-nutrition.canada.ca/api/canadian-nutrient-file/documentation/",
                OGL,
                30.0 * DAY,
                &["nutrient", "nutriment", "food", "aliment", "cnf", "fcen"],
                "",
                &[],
            ),
            d(
                "eccc.geomet",
                "MSC GeoMet OGC API (weather, climate, hydrometric)",
                "API OGC GeoMet du SMC",
                "Environment and Climate Change Canada",
                "api.weather.gc.ca",
                "ogcapi",
                "https://eccc-msc.github.io/open-data/licence/readme_en/",
                OGL,
                3_600.0,
                &[
                    "weather",
                    "météo",
                    "climate",
                    "climat",
                    "hydrometric",
                    "aqhi",
                    "geomet",
                ],
                "",
                &[],
            ),
            d(
                "openparliament",
                "Open Parliament (third-party)",
                "Open Parliament (tiers)",
                "openparliament.ca",
                "api.openparliament.ca",
                "http",
                "https://openparliament.ca/api/",
                "openparliament.ca API terms",
                DAY,
                &[
                    "parliament",
                    "parlement",
                    "bills",
                    "projets de loi",
                    "votes",
                    "hansard",
                ],
                "Third-party publisher, not the House of Commons.",
                &[],
            ),
            d(
                "ns.socrata",
                "Nova Scotia open data (Socrata)",
                "Données ouvertes de la Nouvelle-Écosse",
                "Province of Nova Scotia",
                "data.novascotia.ca",
                "socrata",
                "https://novascotia.ca/opendata/licence.asp",
                "Open Government Licence - Nova Scotia",
                DAY,
                &["nova scotia", "nouvelle-écosse"],
                "",
                &[],
            ),
            d(
                "bc.wfs",
                "BC Geographic Warehouse WFS",
                "Service WFS de la Colombie-Britannique",
                "Province of British Columbia",
                "openmaps.gov.bc.ca",
                "wfs",
                "https://www2.gov.bc.ca/gov/content/data/open-data/open-government-licence-bc",
                "Open Government Licence - British Columbia",
                DAY,
                &["british columbia wfs", "openmaps"],
                "",
                &[],
            ),
        ];
        for (p, h, _, publ, t) in PORTALS {
            v.push(d(
                &format!("ckan.{p}"),
                &format!("{publ} open data catalogue"),
                &format!("Catalogue de données ouvertes : {publ}"),
                publ,
                h,
                "ckan",
                t,
                "Publisher open licence; check each resource",
                DAY,
                &[p, &format!("{p} open data"), "ckan"],
                "",
                &[],
            ));
        }
        v
    })
}

/// Dataset description, or an error naming the known ids.
pub fn get(id: &str) -> R<&'static Dataset> {
    all().iter().find(|d| d.id == id).ok_or_else(|| {
        let known: BTreeSet<_> = all().iter().map(|d| d.id.as_str()).collect();
        Error::Invalid(format!(
            "unknown dataset '{id}'; known: {}",
            known.into_iter().collect::<Vec<_>>().join(", ")
        ))
    })
}

/// Rank exact id, exact alias in either language, then substring matches on titles, aliases and publisher.
pub fn search(text: &str, lang: &str) -> Vec<Value> {
    let q = text.trim().to_lowercase();
    let mut scored: Vec<(u8, &Dataset)> = all()
        .iter()
        .filter_map(|d| {
            let names = [&d.title, &d.title_fr].into_iter().chain(&d.aliases);
            let rank = if q == d.id {
                0
            } else if d.aliases.iter().any(|a| a.to_lowercase() == q) {
                1
            } else if names.into_iter().any(|n| n.to_lowercase().contains(&q))
                || d.publisher.to_lowercase().contains(&q)
            {
                2
            } else {
                return None;
            };
            Some((rank, d))
        })
        .collect();
    scored.sort_by(|a, b| (a.0, &a.1.id).cmp(&(b.0, &b.1.id)));
    scored
        .into_iter()
        .map(|(_, d)| {
            json!({"id": d.id, "title": if lang == "fr" { &d.title_fr } else { &d.title }, "publisher": d.publisher,
                   "protocol": d.protocol, "access": "anonymous, free", "licence": d.licence, "terms": d.terms})
        })
        .collect()
}

/// Hosts of reviewed free datasets: the only destinations transport will contact.
pub fn allowed_hosts() -> BTreeSet<String> {
    all()
        .iter()
        .filter(|d| d.billing == "free" && !d.reviewed.is_empty())
        .flat_map(|d| d.hosts.clone())
        .collect()
}
