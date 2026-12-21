//! Health Canada sources: recall notices (affected-products table), the daily recall export and the Drug Product
//! Database. The daily export lists notices without products or lots, so scope comes from each notice page.
use crate::{Error, R, kv, py};
use regex::Regex;
use scraper::{Html, Node};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

pub const RECALLS: &str = "https://recalls-rappels.canada.ca";
pub const EXPORT: &str = "https://recalls-rappels.canada.ca/sites/default/files/opendata-donneesouvertes/HCRSAMOpenData.json";
pub const DPD: &str = "https://health-products.canada.ca/api/drug/";
pub const DPD_RESOURCES: [&str; 11] = [
    "drugproduct",
    "activeingredient",
    "company",
    "status",
    "route",
    "schedule",
    "therapeuticclass",
    "form",
    "packaging",
    "pharmaceuticalstd",
    "veterinaryspecies",
];
pub const CNF: &str = "https://food-nutrition.canada.ca/api/canadian-nutrient-file/";
pub const CNF_RESOURCES: [&str; 8] = [
    "food",
    "nutrientamount",
    "servingsize",
    "nutrientname",
    "nutrientgroup",
    "nutrientsource",
    "refuseamount",
    "yieldamount",
];

/// One table row: header -> cell text, in header order.
pub type Row = Map<String, Value>;
/// (role, entity).
pub type Participants = Vec<(String, String)>;

static NOTICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:ra-?)?(\d+)$").unwrap());
static AUTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(DIN-HM|DIN|NPN)\s*:?\s*(\d{8})\b").unwrap());
static LOT_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[,;\n]|\s+and\s+").unwrap());

/// 'RA-81816', 'ra81816' or '81816' -> ("RA-81816", 81816).
pub fn notice_id(x: &str) -> R<(String, u64)> {
    let n = NOTICE
        .captures(x.trim())
        .and_then(|m| m[1].parse::<u64>().ok());
    n.map(|n| (format!("RA-{n}"), n))
        .ok_or_else(|| Error::Invalid(format!("invalid recall id '{x}'")))
}

pub fn notice_url(nid: u64) -> String {
    format!("{RECALLS}/en/node/{nid}")
}

/// The affected-products table as the HTML parser events see it, in document order.
#[derive(Default)]
struct Tables {
    section: bool,
    cell: Option<(String, String)>,
    row: Option<Vec<(String, String)>>,
    header: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Tables {
    fn start(&mut self, tag: &str, class: &str) {
        if tag == "section" && class.contains("ar-affected-products") {
            self.section = true;
        } else if self.section && tag == "tr" {
            self.row = Some(vec![]);
        } else if self.section && (tag == "td" || tag == "th") {
            self.cell = Some((tag.into(), String::new()));
        } else if self.section
            && (tag == "br" || tag == "p")
            && let Some((_, t)) = self.cell.as_mut().filter(|c| !c.1.is_empty())
        {
            t.push('\n');
        }
    }

    fn end(&mut self, tag: &str) {
        if tag == "section" && self.section {
            self.section = false;
        } else if self.section && (tag == "td" || tag == "th") {
            if let (Some(c), Some(r)) = (self.cell.take(), self.row.as_mut()) {
                r.push(c);
            }
        } else if self.section
            && tag == "tr"
            && let Some(r) = self.row.take()
        {
            let cells = r.iter().map(|(_, c)| c.trim().to_string()).collect();
            if r.iter().all(|(t, _)| t == "th") {
                self.header = cells;
            } else {
                self.rows.push(cells);
            }
        }
    }

    fn walk(&mut self, n: ego_tree::NodeRef<Node>) {
        match n.value() {
            Node::Element(e) => {
                let tag = e.name();
                self.start(tag, e.attr("class").unwrap_or(""));
                n.children().for_each(|c| self.walk(c));
                self.end(tag);
            }
            Node::Text(t) => {
                if let Some((_, c)) = self.cell.as_mut() {
                    c.push_str(t);
                }
            }
            _ => n.children().for_each(|c| self.walk(c)),
        }
    }
}

/// Rows of the affected-products table keyed by header; empty when the notice has no table.
pub fn affected_products(html: &str) -> Vec<Row> {
    let mut t = Tables::default();
    t.walk(Html::parse_document(html).tree.root());
    t.rows
        .iter()
        .filter(|r| r.iter().any(|c| !c.is_empty()))
        .map(|r| {
            t.header
                .iter()
                .zip(r)
                .map(|(h, c)| (h.clone(), json!(c)))
                .collect()
        })
        .collect()
}

/// 'DIN 02510375' -> 'din:02510375'; NPN and DIN-HM likewise; None when unrecognised. Keeps leading zeros.
pub fn authorization(text: &str) -> Option<String> {
    AUTH.captures(text)
        .map(|m| format!("{}:{}", m[1].to_lowercase(), &m[2]))
}

fn all_lots(t: &str) -> bool {
    ["all lots", "all", "tous les lots"].contains(&t.trim().to_lowercase().as_str())
}

/// Split a lot cell on commas, semicolons, line breaks and " and ".
pub fn lots(text: &str) -> Vec<String> {
    if text.trim().is_empty()
        || all_lots(text)
        || ["n/a", "-"].contains(&text.trim().to_lowercase().as_str())
    {
        return vec![];
    }
    LOT_SPLIT
        .split(text)
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect()
}

/// (fact key, participants, attrs, locator) for each (product, lot) named in the affected-products table.
///
/// A row naming no lot yields one assertion without a lot; attrs record that lot coverage is unknown unless the
/// row says all lots.
pub fn scope_assertions(notice: &str, rows: &[Row]) -> Vec<(String, Participants, Row, String)> {
    let s = |k: &str, r: &Row| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut out = vec![];
    for (i, r) in rows.iter().enumerate().map(|(i, r)| (i + 1, r)) {
        let lot_col = r
            .keys()
            .find(|k| k.to_lowercase().starts_with("lot"))
            .cloned();
        let text = [s("Market Authorization", r), s("DIN", r)]
            .into_iter()
            .find(|x| !x.is_empty())
            .unwrap_or_else(|| r.values().map(py::str).collect::<Vec<_>>().join(" "));
        let Some(auth) = authorization(&text) else {
            continue;
        };
        let mut attrs: Row = r
            .iter()
            .filter(|(k, _)| Some(*k) != lot_col.as_ref())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let cell = lot_col.as_ref().map(|k| s(k, r)).unwrap_or_default();
        let names = lots(&cell);
        let base = vec![
            ("notice".to_string(), format!("recall:{notice}")),
            ("product".to_string(), auth.clone()),
        ];
        if names.is_empty() {
            let all = lot_col.is_some() && all_lots(&cell);
            attrs.insert(
                "lot_coverage".into(),
                json!(if all { "all" } else { "unknown" }),
            );
            out.push((
                format!("scope|{notice}|{auth}|"),
                base.clone(),
                attrs.clone(),
                format!("affected-products row {i}"),
            ));
        }
        let din = auth.split(':').nth(1).unwrap_or("");
        for (j, lot) in names.iter().enumerate().map(|(j, l)| (j + 1, l)) {
            let mut p = base.clone();
            p.push(("lot".into(), format!("lot:{din}/{lot}")));
            out.push((
                format!("scope|{notice}|{auth}|{lot}"),
                p,
                attrs.clone(),
                format!("affected-products row {i}, lot {j}"),
            ));
        }
    }
    out
}

fn resource_url(
    base: &str,
    known: &[&str],
    name: &str,
    resource: &str,
    params: &[(String, String)],
) -> R<String> {
    if !known.contains(&resource) {
        return Err(Error::Invalid(format!(
            "unknown {name} resource '{resource}'; known: {}",
            known.join(", ")
        )));
    }
    let q = py::merge(kv(&[("lang", "en"), ("type", "json")]), params);
    Ok(format!(
        "{base}{resource}/?{}",
        q.iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&")
    ))
}

pub fn dpd_url(resource: &str, params: &[(String, String)]) -> R<String> {
    resource_url(DPD, &DPD_RESOURCES, "DPD", resource, params)
}

pub fn cnf_url(resource: &str, params: &[(String, String)]) -> R<String> {
    resource_url(CNF, &CNF_RESOURCES, "CNF", resource, params)
}
