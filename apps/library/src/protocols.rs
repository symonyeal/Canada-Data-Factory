//! Reusable protocol readers: CKAN, OGC API Features, Socrata, WFS, ArcGIS REST and Open Parliament.
//!
//! Each reader is a pair: a URL builder for one page, and a parser returning (items, next URL) from that page.
//! [`paginate`] drives them with duplicate-page and repeated-cursor detection and an item cap, and reports whether
//! the result is complete.
use crate::{Error, R, kv, py, registry};
use serde_json::Value;
use std::collections::HashSet;

/// (doc, url) -> (items, next url).
pub type Parse<'a> = &'a dyn Fn(&Value, &str) -> R<(Vec<Value>, Option<String>)>;

/// (items, complete). The walk stops at `cap` items; a repeated cursor or page is an error, since the result could
/// not be trusted as complete.
pub fn paginate(
    get: &mut dyn FnMut(&str) -> R<Value>,
    url: &str,
    parse: Parse,
    cap: usize,
) -> R<(Vec<Value>, bool)> {
    let (mut items, mut urls, mut pages) = (vec![], HashSet::new(), HashSet::new());
    let mut url = Some(url.to_string());
    while let Some(u) = url.clone().filter(|_| items.len() < cap) {
        if !urls.insert(u.clone()) {
            return Err(Error::Source(format!("repeated cursor {u}")));
        }
        let (page, next) = parse(&get(&u)?, &u)?;
        if !page.is_empty() && !pages.insert(py::key(&Value::Array(page.clone()))) {
            return Err(Error::Source(format!("duplicate page at {u}")));
        }
        items.extend(page);
        url = next;
    }
    let complete = url.is_none() && items.len() <= cap;
    items.truncate(cap);
    Ok((items, complete))
}

/// Integer value of query parameter `k` in `url`, as written after `k=`.
fn param(url: &str, k: &str) -> i64 {
    url.split(&format!("{k}="))
        .nth(1)
        .and_then(|t| t.split('&').next()?.parse().ok())
        .unwrap_or(0)
}

// ---- CKAN ---------------------------------------------------------------------------------------------------
pub const CKAN_ACTIONS: [&str; 9] = [
    "package_search",
    "package_show",
    "organization_list",
    "group_list",
    "tag_list",
    "resource_show",
    "datastore_search",
    "organization_show",
    "group_show",
];

pub fn ckan_url(portal: &str, action: &str, params: &[(String, String)]) -> R<String> {
    let Some((_, host, prefix, ..)) = registry::PORTALS.iter().find(|p| p.0 == portal) else {
        let known: Vec<_> = registry::PORTALS.iter().map(|p| p.0).collect();
        return Err(Error::Invalid(format!(
            "unknown CKAN portal '{portal}'; known: {}",
            known.join(", ")
        )));
    };
    if !CKAN_ACTIONS.contains(&action) {
        return Err(Error::Invalid(format!(
            "unsupported CKAN action '{action}'; supported: {}",
            CKAN_ACTIONS.join(", ")
        )));
    }
    let q = if params.is_empty() {
        String::new()
    } else {
        format!("?{}", py::urlencode(params))
    };
    Ok(format!("https://{host}{prefix}/api/3/action/{action}{q}"))
}

pub fn ckan_result(doc: &Value) -> R<Value> {
    if doc["success"].as_bool() != Some(true) {
        return Err(Error::Source(format!(
            "CKAN error: {}",
            py::str(&doc["error"])
        )));
    }
    Ok(doc["result"].clone())
}

/// package_search pages of `rows` results, advanced through the `start` parameter.
pub fn ckan_search_parse(rows: i64) -> impl Fn(&Value, &str) -> R<(Vec<Value>, Option<String>)> {
    move |doc, url| {
        let r = ckan_result(doc)?;
        let start = url
            .split_once('?')
            .map_or("", |x| x.1)
            .split('&')
            .find_map(|p| p.strip_prefix("start="))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0i64);
        let res = r["results"].as_array().cloned().unwrap_or_default();
        let next = start + rows;
        let more = next < r["count"].as_i64().unwrap_or(0) && !res.is_empty();
        Ok((
            res,
            more.then(|| url.replace(&format!("start={start}"), &format!("start={next}"))),
        ))
    }
}

// ---- OGC API Features (MSC GeoMet) ----------------------------------------------------------------------------
pub const GEOMET: &str = "https://api.weather.gc.ca";

pub fn ogc_url(collection: &str, limit: usize, params: &[(String, String)]) -> String {
    let q = py::merge(kv(&[("f", "json"), ("limit", &limit.to_string())]), params);
    format!(
        "{GEOMET}/collections/{collection}/items?{}",
        py::urlencode(&q)
    )
}

pub fn ogc_parse(doc: &Value, _url: &str) -> R<(Vec<Value>, Option<String>)> {
    let next = doc["links"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|l| l["rel"] == "next")
        .and_then(|l| l["href"].as_str())
        .map(String::from);
    let feats = doc["features"].as_array().cloned().unwrap_or_default();
    let next = next.filter(|_| !feats.is_empty());
    Ok((feats, next))
}

// ---- Socrata (Nova Scotia) ------------------------------------------------------------------------------------
pub const SOCRATA: &str = "https://data.novascotia.ca";

/// SoQL parameters are given without their `$`.
pub fn socrata_url(id: &str, limit: usize, soql: &[(String, String)]) -> String {
    let extra: Vec<_> = soql
        .iter()
        .map(|(k, v)| (format!("${k}"), v.clone()))
        .collect();
    let q = py::merge(
        kv(&[
            ("$limit", &limit.to_string()),
            ("$offset", "0"),
            ("$order", ":id"),
        ]),
        &extra,
    );
    format!("{SOCRATA}/resource/{id}.json?{}", py::urlencode(&q))
}

pub fn socrata_parse(limit: usize) -> impl Fn(&Value, &str) -> R<(Vec<Value>, Option<String>)> {
    move |doc, url| {
        let off = param(url, "%24offset");
        let rows = doc.as_array().cloned().unwrap_or_default();
        let next = (rows.len() == limit).then(|| {
            url.replace(
                &format!("%24offset={off}"),
                &format!("%24offset={}", off + limit as i64),
            )
        });
        Ok((rows, next))
    }
}

// ---- WFS (BC Geographic Warehouse) ------------------------------------------------------------------------------
pub const BC_WFS: &str = "https://openmaps.gov.bc.ca/geo/pub/wfs";

pub fn wfs_url(type_name: &str, count: usize, params: &[(String, String)]) -> String {
    let base = kv(&[
        ("service", "WFS"),
        ("version", "2.0.0"),
        ("request", "GetFeature"),
        ("typeName", type_name),
        ("outputFormat", "json"),
        ("count", &count.to_string()),
        ("startIndex", "0"),
        ("sortBy", "OBJECTID"),
    ]);
    format!("{BC_WFS}?{}", py::urlencode(&py::merge(base, params)))
}

pub fn wfs_parse(count: usize) -> impl Fn(&Value, &str) -> R<(Vec<Value>, Option<String>)> {
    move |doc, url| {
        let start = param(url, "startIndex");
        let feats = doc["features"].as_array().cloned().unwrap_or_default();
        let next = (feats.len() == count).then(|| {
            url.replace(
                &format!("startIndex={start}"),
                &format!("startIndex={}", start + count as i64),
            )
        });
        Ok((feats, next))
    }
}

// ---- ArcGIS REST feature layers -----------------------------------------------------------------------------------
pub fn arcgis_url(
    layer: &str,
    where_: &str,
    offset: usize,
    count: usize,
    params: &[(String, String)],
) -> String {
    let base = kv(&[
        ("where", where_),
        ("outFields", "*"),
        ("f", "json"),
        ("resultOffset", &offset.to_string()),
        ("resultRecordCount", &count.to_string()),
        ("orderByFields", "OBJECTID"),
    ]);
    format!(
        "{}/query?{}",
        layer.trim_end_matches('/'),
        py::urlencode(&py::merge(base, params))
    )
}

/// ArcGIS signals more rows with exceededTransferLimit rather than a cursor.
pub fn arcgis_parse(count: usize) -> impl Fn(&Value, &str) -> R<(Vec<Value>, Option<String>)> {
    move |doc, url| {
        if doc.get("error").is_some() {
            return Err(Error::Source(format!("ArcGIS error: {}", doc["error"])));
        }
        let off = param(url, "resultOffset");
        let feats = doc["features"].as_array().cloned().unwrap_or_default();
        let more = doc["exceededTransferLimit"].as_bool() == Some(true) && !feats.is_empty();
        let next = more.then(|| {
            url.replace(
                &format!("resultOffset={off}"),
                &format!("resultOffset={}", off + count as i64),
            )
        });
        Ok((feats, next))
    }
}

// ---- Open Parliament -----------------------------------------------------------------------------------------
pub const PARL: &str = "https://api.openparliament.ca";

pub fn parl_url(path: &str, limit: usize, params: &[(String, String)]) -> String {
    let q = py::merge(
        kv(&[("format", "json"), ("limit", &limit.to_string())]),
        params,
    );
    format!("{PARL}/{}/?{}", path.trim_matches('/'), py::urlencode(&q))
}

pub fn parl_parse(doc: &Value, _url: &str) -> R<(Vec<Value>, Option<String>)> {
    let next = doc["pagination"]["next_url"]
        .as_str()
        .filter(|n| !n.is_empty())
        .map(|n| {
            if n.starts_with("http") {
                n.to_string()
            } else {
                format!("{PARL}{n}")
            }
        });
    let items = doc
        .get("objects")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| vec![doc.clone()]);
    Ok((items, next))
}
