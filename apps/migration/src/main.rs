//! Builds flows.js, the dashboard's data: interprovincial migrants by origin and destination
//! (Statistics Canada 17-10-0022-01), July 1 population (17-10-0009-01) and each region's
//! annual measures. Usage: `migration` from this folder; tables are cached in data/raw.
//!
//! Legend (one period y, July 1 of y to June 30 of y + 1; regions in NAMES order):
//!   m[i][j] : migrants from region i to region j, m[i][i] = None
//!   arr(a) = Σ_i m[i][a],  dep(a) = Σ_j m[a][j],  net(a) = arr(a) − dep(a)
//!   p[a] : July 1, y population;  rate(a) = 1000 net(a) / p[a]
//!   rank(a) = 1 + |{b : rate(b) > rate(a)}|, so 1 is the highest rate and ties share the better rank
use serde_json::{Value, json};
use statcan::{E, Table};
use std::{collections::BTreeMap, fs, path::Path};

const NAMES: [&str; 13] = [
    "Yukon",
    "Northwest Territories",
    "Nunavut",
    "British Columbia",
    "Alberta",
    "Saskatchewan",
    "Manitoba",
    "Ontario",
    "Quebec",
    "New Brunswick",
    "Prince Edward Island",
    "Nova Scotia",
    "Newfoundland and Labrador",
];
const N: usize = NAMES.len();
/// Reporting periods shown; the last is preliminary.
const Y0: i32 = 2000;
const Y1: i32 = 2025;
/// The release note this build was reviewed against; a new release stops the build for review.
const NOTE: &str = "final up to 2024/2025 and preliminary for 2025/2026";

type Matrix = [[Option<u64>; N]; N];

fn region(s: &str, suffix: &str) -> Result<usize, E> {
    let name = s.strip_suffix(suffix).unwrap_or(s);
    NAMES
        .iter()
        .position(|&x| x == name)
        .ok_or_else(|| format!("unknown region {s}").into())
}

/// Every route of every period from Y0 to Y1, rejecting units, flags or gaps not reviewed.
fn flows(t: &mut Table) -> Result<BTreeMap<i32, Matrix>, E> {
    if !t.meta.contains(NOTE) {
        return Err("review the release notes before updating the displayed periods".into());
    }
    let mut out: BTreeMap<i32, Matrix> = BTreeMap::new();
    t.each(|r| {
        let y = r.year()?;
        if y < Y0 {
            return Ok(());
        }
        if r.get("REF_DATE") != format!("{y}/{}", y + 1)
            || !r.get("STATUS").is_empty()
            || r.get("SCALAR_FACTOR") != "units"
            || r.get("UOM") != "Persons"
        {
            return Err("unsupported period, status or units".into());
        }
        let i = region(r.get("GEO"), ", province of origin")?;
        let j = region(
            r.get("Geography, province of destination"),
            ", province of destination",
        )?;
        let v = r.get("VALUE");
        let m = out.entry(y).or_insert([[None; N]; N]);
        if i == j || m[i][j].is_some() || v.is_empty() || !v.bytes().all(|c| c.is_ascii_digit()) {
            return Err(format!("invalid or duplicate route {y} {i} {j}").into());
        }
        m[i][j] = Some(v.parse()?);
        Ok(())
    })?;
    if !out.keys().copied().eq(Y0..=Y1) {
        return Err("review the reporting periods".into());
    }
    if out
        .values()
        .any(|m| m.iter().flatten().filter(|x| x.is_some()).count() != N * (N - 1))
    {
        return Err("missing route".into());
    }
    Ok(out)
}

/// July 1 population of each region for each period's first year.
fn population(t: &mut Table) -> Result<BTreeMap<i32, [u64; N]>, E> {
    let mut out: BTreeMap<i32, [Option<u64>; N]> = BTreeMap::new();
    t.each(|r| {
        let d = r.get("REF_DATE");
        let (Some(y), Some(i)) = (
            d.strip_suffix("-07-01").and_then(|y| y.parse::<i32>().ok()),
            NAMES.iter().position(|&x| x == r.get("GEO")),
        ) else {
            return Ok(());
        };
        if (Y0..=Y1).contains(&y) {
            let (x, _) = r.value()?;
            let q = &mut out.entry(y).or_insert([None; N])[i];
            if q.is_some() {
                return Err(format!("duplicate July 1 population for {y}, {}", NAMES[i]).into());
            }
            *q = x.map(|x| x as u64);
        }
        Ok(())
    })?;
    (Y0..=Y1)
        .map(|y| {
            let p = out.get(&y).ok_or(format!("no July 1 population for {y}"))?;
            let mut q = [0; N];
            for (a, x) in p.iter().enumerate() {
                q[a] = x.ok_or(format!("missing July 1 population for {y}, {}", NAMES[a]))?;
            }
            Ok((y, q))
        })
        .collect()
}

/// Arrivals, departures, net, rate and rank of every region, and the median rate.
fn measures(m: &Matrix, p: &[u64; N]) -> Value {
    let arr: Vec<i64> = (0..N)
        .map(|a| m.iter().filter_map(|r| r[a]).sum::<u64>() as i64)
        .collect();
    let dep: Vec<i64> = (0..N)
        .map(|a| m[a].iter().flatten().sum::<u64>() as i64)
        .collect();
    let net: Vec<i64> = (0..N).map(|a| arr[a] - dep[a]).collect();
    let rate: Vec<f64> = (0..N)
        .map(|a| 1000.0 * net[a] as f64 / p[a] as f64)
        .collect();
    let rank: Vec<usize> = rate
        .iter()
        .map(|x| 1 + rate.iter().filter(|r| *r > x).count())
        .collect();
    let mut s = rate.clone();
    s.sort_by(f64::total_cmp);
    let median = if N % 2 == 1 {
        s[N / 2]
    } else {
        (s[N / 2 - 1] + s[N / 2]) / 2.0
    };
    json!({"arr": arr, "dep": dep, "net": net, "rate": rate, "rank": rank, "median": median})
}

fn main() -> Result<(), E> {
    let raw = Path::new("data/raw");
    let mut ft = Table::open(raw, "17100022")?;
    let mut pt = Table::open(raw, "17100009")?;
    let f = flows(&mut ft)?;
    let p = population(&mut pt)?;
    let years: serde_json::Map<String, Value> =
        f.iter().map(|(y, m)| (y.to_string(), json!(m))).collect();
    let pop: serde_json::Map<String, Value> =
        p.iter().map(|(y, q)| (y.to_string(), json!(q))).collect();
    let measures: serde_json::Map<String, Value> = f
        .iter()
        .map(|(y, m)| (y.to_string(), measures(m, &p[y])))
        .collect();
    let d = json!({"names": NAMES, "years": years, "sha256": ft.source["sha256"],
        "population": pop, "measures": measures, "sources": [ft.source, pt.source]});
    let out = Path::new("site/flows.js");
    let part = out.with_extension("js.part");
    fs::write(
        &part,
        format!("const atlas={};\n", serde_json::to_string(&d)?),
    )?;
    fs::rename(&part, out)?;
    println!("{} bytes, {}", fs::metadata(out)?.len(), d["sha256"]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hand-computed fixture: routes 0→1 and 2→3 of 10 persons each, population 1000 everywhere.
    #[test]
    fn measures_fixture() {
        let m: Matrix = std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                (i != j).then_some(if (i, j) == (0, 1) || (i, j) == (2, 3) {
                    10
                } else {
                    0
                })
            })
        });
        let d = measures(&m, &[1000; N]);
        let mut net = [0i64; N];
        (net[0], net[1], net[2], net[3]) = (-10, 10, -10, 10);
        let mut rank = [3usize; N];
        (rank[0], rank[1], rank[2], rank[3]) = (12, 1, 12, 1);
        assert_eq!(d["arr"], json!([0, 10, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert_eq!(d["dep"], json!([10, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert_eq!(d["net"], json!(net));
        assert_eq!(d["rate"], json!(net.map(|x| x as f64)));
        // Ties share the better rank.
        assert_eq!(d["rank"], json!(rank));
        assert_eq!(d["median"], 0.0);
    }
}
