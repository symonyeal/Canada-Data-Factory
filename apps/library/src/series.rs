//! Series adapters: several series over one date interval in one request.
//!
//! Each adapter maps (series, start, end) to a URL and parses the response into observation rows
//! (series, ref_date, value, status). value is the published decimal as text; None means the publisher withheld
//! it. A date with no row was not published (weekends, holidays, not-yet-released periods).
use crate::{Error, R, py};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::collections::BTreeSet;

pub const VALET: &str = "https://www.bankofcanada.ca/valet";
pub const WDS: &str = "https://www150.statcan.gc.ca/t1/wds/rest";

/// (series, ref_date, value, status).
pub type Row = (String, String, Option<String>, Option<String>);

/// (rows, metadata per series).
pub type Parsed = R<(Vec<Row>, Value)>;

pub struct Adapter {
    /// Most series one request may carry.
    pub cap: usize,
    pub url: fn(&[String], &str, &str) -> String,
    /// (body, series, start, end) -> (rows, metadata per series).
    pub parse: fn(&[u8], &[String], &str, &str) -> Parsed,
    /// Canonical series identifier, or an error for a malformed one.
    pub norm: fn(&str) -> R<String>,
}

pub fn adapter(dataset: &str) -> Option<Adapter> {
    match dataset {
        "boc.valet" => Some(Adapter {
            cap: 40,
            url: valet_url,
            parse: valet_parse,
            norm: |s| Ok(s.trim().to_uppercase()),
        }),
        "statcan.vector" => Some(Adapter {
            cap: 100,
            url: wds_url,
            parse: wds_parse,
            norm: vector_id,
        }),
        _ => None,
    }
}

fn source(m: String) -> Error {
    Error::Source(m)
}

fn pylist<'a>(x: impl IntoIterator<Item = &'a String>) -> String {
    let v: BTreeSet<_> = x.into_iter().collect();
    format!(
        "[{}]",
        v.iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub fn valet_url(series: &[String], start: &str, end: &str) -> String {
    format!(
        "{VALET}/observations/{}/json?start_date={start}&end_date={end}",
        series.join(",")
    )
}

pub fn valet_parse(body: &[u8], series: &[String], start: &str, end: &str) -> Parsed {
    let d: Value = serde_json::from_slice(body)?;
    let detail = d["seriesDetail"].as_object().cloned().unwrap_or_default();
    let got: BTreeSet<&String> = detail.keys().collect();
    if got != series.iter().collect() {
        return Err(source(format!(
            "Valet returned series {} for {}",
            pylist(got),
            pylist(series)
        )));
    }
    let mut rows = vec![];
    for o in d["observations"]
        .as_array()
        .ok_or_else(|| source("Valet response has no observations".into()))?
    {
        let day = o["d"].as_str().unwrap_or_default();
        if !(start <= day && day <= end) {
            return Err(source(format!("Valet date {day} outside {start}..{end}")));
        }
        for s in series.iter().filter(|s| o.get(s.as_str()).is_some()) {
            let v = match &o[s]["v"] {
                Value::String(x) if !x.is_empty() => Some(x.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            };
            let status = v.is_none().then(|| "blank".to_string());
            rows.push((s.clone(), day.to_string(), v, status));
        }
    }
    let meta = detail
        .iter()
        .map(|(s, x)| {
            let unit = x["metadata"]["unit"]
                .as_str()
                .filter(|u| !u.is_empty())
                .map_or(x["description"].clone(), |u| json!(u));
            (s.clone(), json!({"label": x["label"], "unit": unit}))
        })
        .collect();
    Ok((rows, Value::Object(meta)))
}

/// 'v41690973', 'V41690973' or '41690973' -> 'v41690973'.
pub fn vector_id(s: &str) -> R<String> {
    let t = s.trim().to_lowercase();
    match t.strip_prefix('v').unwrap_or(&t).parse::<i64>() {
        Ok(n) if n > 0 => Ok(format!("v{n}")),
        _ => Err(Error::Invalid(format!("invalid vector '{s}'"))),
    }
}

pub fn wds_url(series: &[String], start: &str, end: &str) -> String {
    let ids: Vec<String> = series.iter().map(|s| format!("\"{}\"", &s[1..])).collect();
    format!(
        "{WDS}/getDataFromVectorByReferencePeriodRange?vectorIds={}&startRefPeriod={start}&endReferencePeriod={end}",
        py::quote(&ids.join(","), "/")
    )
}

#[derive(Deserialize)]
struct Item {
    status: Option<Value>,
    object: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Obj {
    vector_id: i64,
    product_id: Option<Value>,
    coordinate: Option<Value>,
    vector_data_point: Vec<Point>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Point {
    ref_per: String,
    value: Option<Box<RawValue>>,
    decimals: Option<Value>,
    status_code: Option<Value>,
    symbol_code: Option<Value>,
}

/// WDS returns floats; `decimals` gives the published precision, so each value is re-quantized exactly from its
/// JSON text, half to even.
pub fn wds_parse(body: &[u8], series: &[String], start: &str, end: &str) -> Parsed {
    let items: Vec<Item> = serde_json::from_slice(body)?;
    let (mut rows, mut meta) = (vec![], serde_json::Map::new());
    for it in items {
        let raw = it.object.as_ref().map_or("null", |o| o.get());
        if it.status.as_ref().and_then(Value::as_str) != Some("SUCCESS") {
            let st = it.status.as_ref().map_or("None".into(), py::str);
            return Err(source(format!("WDS status {st}: {raw}")));
        }
        let o: Obj = serde_json::from_str(raw)?;
        let s = format!("v{}", o.vector_id);
        if !series.contains(&s) {
            return Err(source(format!("WDS returned unrequested vector {s}")));
        }
        meta.insert(
            s.clone(),
            json!({"productId": o.product_id, "coordinate": o.coordinate}),
        );
        for p in o.vector_data_point {
            if !(start <= p.ref_per.as_str() && p.ref_per.as_str() <= end) {
                return Err(source(format!(
                    "WDS period {} outside {start}..{end}",
                    p.ref_per
                )));
            }
            let v = p
                .value
                .map(|v| v.get().to_string())
                .filter(|t| t != "null")
                .map(|t| {
                    match p
                        .decimals
                        .as_ref()
                        .and_then(|d| d.as_i64().or_else(|| d.as_str()?.parse().ok()))
                    {
                        Some(k) => quantize(&t, k),
                        None if p.decimals.as_ref().is_some_and(|d| !d.is_null()) => {
                            quantize(&t, 0)
                        }
                        None => decimal_str(&t),
                    }
                });
            let codes: Vec<String> = [
                ("statusCode", &p.status_code),
                ("symbolCode", &p.symbol_code),
            ]
            .into_iter()
            .filter(|(_, c)| truthy(c))
            .map(|(k, c)| format!("{k}={}", py::str(c.as_ref().unwrap())))
            .collect();
            rows.push((
                s.clone(),
                p.ref_per,
                v,
                (!codes.is_empty()).then(|| codes.join(";")),
            ));
        }
    }
    Ok((rows, Value::Object(meta)))
}

fn truthy(c: &Option<Value>) -> bool {
    match c {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// Decimal digits of a JSON number: (negative, digits, exponent) with value = ±digits × 10^exponent.
fn parts(t: &str) -> (bool, Vec<u8>, i64) {
    let (neg, t) = t.strip_prefix('-').map_or((false, t), |x| (true, x));
    let (m, e) = t
        .split_once(['e', 'E'])
        .map_or((t, 0), |(m, e)| (m, e.parse().unwrap_or(0)));
    let (i, f) = m.split_once('.').unwrap_or((m, ""));
    let digits = i.bytes().chain(f.bytes()).map(|b| b - b'0').collect();
    (neg, digits, e - f.len() as i64)
}

/// `str(Decimal(t).quantize(Decimal(10) ** -k))`: rounded half to even, k digits after the point.
pub fn quantize(t: &str, k: i64) -> String {
    let (neg, mut d, e) = parts(t);
    let shift = e + k;
    if shift >= 0 {
        d.extend(std::iter::repeat_n(0, shift as usize));
    } else {
        let cut = (-shift) as usize;
        let keep = d.len().saturating_sub(cut);
        let (head, tail) = (
            d[..keep].to_vec(),
            if cut > d.len() {
                vec![]
            } else {
                d[keep..].to_vec()
            },
        );
        let pad = cut.saturating_sub(d.len());
        let first = if pad > 0 {
            0
        } else {
            tail.first().copied().unwrap_or(0)
        };
        let rest = if pad > 0 {
            d.iter().any(|&x| x > 0)
        } else {
            tail[1..].iter().any(|&x| x > 0)
        };
        d = head;
        let odd = d.last().is_some_and(|x| x % 2 == 1);
        if first > 5 || (first == 5 && (rest || odd)) {
            let mut i = d.len();
            loop {
                if i == 0 {
                    d.insert(0, 1);
                    break;
                }
                i -= 1;
                if d[i] == 9 {
                    d[i] = 0;
                } else {
                    d[i] += 1;
                    break;
                }
            }
        }
    }
    let k = k.max(0) as usize;
    while d.len() < k + 1 {
        d.insert(0, 0);
    }
    while d.len() > k + 1 && d[0] == 0 {
        d.remove(0);
    }
    let s: String = d.iter().map(|x| (b'0' + x) as char).collect();
    let (i, f) = s.split_at(s.len() - k);
    format!(
        "{}{i}{}{f}",
        if neg { "-" } else { "" },
        if k > 0 { "." } else { "" }
    )
}

/// `str(Decimal(t))` for a JSON number without a precision: the text, exponent written as `E+n`.
fn decimal_str(t: &str) -> String {
    match t.split_once(['e', 'E']) {
        Some((m, e)) if e.starts_with(['+', '-']) => format!("{m}E{e}"),
        Some((m, e)) => format!("{m}E+{e}"),
        None => t.to_string(),
    }
}
