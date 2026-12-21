//! Paged, cached queries against Statistics Canada's ArcGIS map services.
//! Legend: l layer id; w filter (SQL where clause); p extra query parameters; n OBJECTIDs per
//! request; o OBJECTIDs; c one chunk of them; d cache directory.
//!
//! The boundary service fails in two ways. Some load-balanced nodes answer with HTTP 500, an HTML
//! page or a JSON `error`: `net::json` retries those. A request holding a very large feature (Nunavut's
//! Qikiqtaaluk, Unorganized: 25 MB) fails every time: the chunk is halved until single features remain.
use crate::{E, net, read, write};
use reqwest::Url;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const BOUNDARIES: &str =
    "https://geo.statcan.gc.ca/geo_wa/rest/services/2021/Cartographic_boundary_files/MapServer";
/// Seconds allowed for one request; the largest pages take minutes.
const T: u64 = 600;

fn url(l: u32, p: &[(&str, &str)]) -> Result<String, E> {
    Ok(Url::parse_with_params(&format!("{BOUNDARIES}/{l}/query"), p)?.into())
}

/// Every feature of layer `l` matching `w`, requested `n` OBJECTIDs at a time in OBJECTID order with
/// the parameters `p` (fields, spatial reference, generalisation, quantization). Each answer is cached
/// as `d/<first>-<last>.json` and reused, so an interrupted fetch resumes; the paths are returned in order.
pub fn pages(l: u32, w: &str, p: &[(&str, &str)], n: usize, d: &Path) -> Result<Vec<PathBuf>, E> {
    let ids = net::json(
        &url(l, &[("where", w), ("returnIdsOnly", "true"), ("f", "json")])?,
        T,
    )?;
    if ids.get("error").is_some() || !(ids["objectIds"].is_array() || ids["objectIds"].is_null()) {
        return Err(format!("layer {l}: no object ids: {ids}").into());
    }
    // An empty match is answered with null ids: no pages.
    let mut o: Vec<i64> = ids["objectIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    o.sort_unstable();
    let mut out = Vec::new();
    for c in o.chunks(n) {
        chunk(l, p, c, d, &mut out)?;
    }
    Ok(out)
}

fn chunk(l: u32, p: &[(&str, &str)], c: &[i64], d: &Path, out: &mut Vec<PathBuf>) -> Result<(), E> {
    let f = d.join(format!("{}-{}.json", c[0], c[c.len() - 1]));
    if !f.exists() {
        let ids = c.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let mut q = vec![
            ("objectIds", ids.as_str()),
            ("orderByFields", "OBJECTID"),
            ("f", "json"),
        ];
        q.extend_from_slice(p);
        match net::json(&url(l, &q)?, T) {
            Ok(v) => {
                if v["features"].as_array().map(Vec::len) != Some(c.len()) {
                    return Err(format!(
                        "layer {l} objects {}-{}: partial answer",
                        c[0],
                        c[c.len() - 1]
                    )
                    .into());
                }
                write(&f, &v)?;
                eprintln!("layer {l}: objects {}-{}", c[0], c[c.len() - 1]);
            }
            Err(e) if c.len() > 1 => {
                eprintln!("layer {l}: splitting {}-{} after {e}", c[0], c[c.len() - 1]);
                let (a, b) = c.split_at(c.len() / 2);
                chunk(l, p, a, d, out)?;
                return chunk(l, p, b, d, out);
            }
            Err(e) => return Err(e),
        }
    }
    out.push(f);
    Ok(())
}

/// The features of cached pages, in order.
pub fn features(pages: &[PathBuf]) -> Result<Vec<Value>, E> {
    let mut out = Vec::new();
    for f in pages {
        let mut v = read(f)?;
        match v["features"].take() {
            Value::Array(a) => out.extend(a),
            _ => return Err(format!("{}: no features", f.display()).into()),
        }
    }
    Ok(out)
}
