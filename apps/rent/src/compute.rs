//! Published observations to derived series and headline facts; no I/O or export format.
//! Legend: p places; o observations; v values keyed by (measure, category, place, year);
//! b CPI base year; pr province; z observed value; f headline facts.
use crate::place::{Input, Lineage, Obs, Place};
use serde::Serialize;
#[cfg(test)]
use serde_json::json;
use std::collections::BTreeMap;

/// Add derived observations in natural-key order and compute facts from the complete set.
pub fn enrich(p: &[Place], o: &mut Vec<Obs>) -> Facts {
    o.extend(derive(p, o));
    o.sort_by_key(Obs::key);
    facts(p, o)
}

/// Headline quantities keep availability and units explicit before serialization.
#[derive(Default, Serialize)]
pub struct Facts {
    cpi_rent: Option<CpiRent>,
    metro_real_rent: Option<MetroRent>,
    top_rent: Option<TopRent>,
    burden: Option<Burden>,
    core_need: Option<CoreNeed>,
    vacancy: Option<Vacancy>,
    top_community: Option<Community>,
}
#[derive(Serialize)]
struct CpiRent {
    from: i32,
    to: i32,
    rent_pct: f64,
    all_pct: f64,
}
#[derive(Serialize)]
struct MetroRent {
    from: i32,
    to: i32,
    median_pct: f64,
    areas: usize,
}
#[derive(Serialize)]
struct TopRent {
    year: i32,
    place: String,
    name: String,
    rent: f64,
}
#[derive(Serialize)]
struct Burden {
    #[serde(rename = "2016")]
    y2016: f64,
    #[serde(rename = "2021")]
    y2021: f64,
}
#[derive(Serialize)]
struct CoreNeed {
    from: i32,
    to: i32,
    from_pct: f64,
    to_pct: f64,
}
#[derive(Serialize)]
struct Vacancy {
    year: i32,
    pct: f64,
    low_year: i32,
    low_pct: f64,
}
#[derive(Serialize)]
struct Community {
    place: String,
    name: String,
    pct: f64,
}

type Key = (String, String, String, i32);
type V = BTreeMap<Key, f64>;

fn lookup(o: &[Obs]) -> V {
    o.iter().filter_map(|x| Some((x.key(), x.value?))).collect()
}

fn get(v: &V, m: &str, cat: &str, k: &str, y: i32) -> Option<f64> {
    v.get(&(m.to_owned(), cat.to_owned(), k.to_owned(), y))
        .copied()
}

fn derived(m: &str, cat: &str, k: &str, y: i32, x: f64, src: &str) -> Obs {
    let mut o = Obs::new(m, cat, k, y, Some(x), src);
    o.status = "derived".into();
    o
}

/// province key "pr-<code>" of place `k`
fn province(pr: &BTreeMap<&str, &str>, k: &str) -> String {
    format!("pr-{}", pr.get(k).copied().unwrap_or_default())
}

/// Rent deflated with the province's all-items CPI (province key `g`) in base-year dollars,
/// and its change on the previous year.
fn derive_rent(d: &mut Vec<Obs>, v: &V, g: &str, b: i32, x: &Obs, z: f64) {
    if let (Some(c0), Some(c1)) = (get(v, "cpi", "all", g, x.year), get(v, "cpi", "all", g, b)) {
        d.push(derived(
            "rent_real",
            &x.cat,
            &x.place,
            x.year,
            z * c1 / c0,
            "derived: 34100133 x 18100005",
        ));
    }
    if let Some(z0) = get(v, "rent", &x.cat, &x.place, x.year - 1)
        && z0 > 0.0
    {
        d.push(derived(
            "rent_change",
            &x.cat,
            &x.place,
            x.year,
            100.0 * (z / z0 - 1.0),
            "derived: 34100133",
        ));
    }
}

/// The rent CPI relative to all items, and its inflation on the previous year.
fn derive_cpi_rent(d: &mut Vec<Obs>, v: &V, x: &Obs, z: f64) {
    if let Some(c) = get(v, "cpi", "all", &x.place, x.year) {
        d.push(derived(
            "rent_relative",
            "",
            &x.place,
            x.year,
            100.0 * z / c,
            "derived: 18100005",
        ));
    }
    if let Some(z0) = get(v, "cpi", "rent", &x.place, x.year - 1) {
        d.push(derived(
            "rent_inflation",
            "",
            &x.place,
            x.year,
            100.0 * (z / z0 - 1.0),
            "derived: 18100005",
        ));
    }
}

/// Starts per 1,000 residents and the apartment share of total starts.
fn derive_starts(d: &mut Vec<Obs>, v: &V, x: &Obs, z: f64) {
    if let Some(n) = get(v, "population", "", &x.place, x.year)
        && n > 0.0
    {
        d.push(derived(
            "starts_per_1000",
            "",
            &x.place,
            x.year,
            1000.0 * z / n,
            "derived: 34100126 / 17100005",
        ));
    }
    if let Some(a) = get(v, "starts", "apartment", &x.place, x.year)
        && z > 0.0
    {
        d.push(derived(
            "apartment_share",
            "",
            &x.place,
            x.year,
            100.0 * a / z,
            "derived: 34100126",
        ));
    }
}

/// Keys of the observations that calculation `x` reads.
fn input_keys(x: &Obs, pr: &BTreeMap<&str, &str>, b: i32) -> Vec<Key> {
    let key = |m: &str, c: &str, k: &str, y| (m.to_owned(), c.to_owned(), k.to_owned(), y);
    match x.measure.as_str() {
        "rent_real" => {
            let g = province(pr, &x.place);
            vec![
                key("rent", &x.cat, &x.place, x.year),
                key("cpi", "all", &g, x.year),
                key("cpi", "all", &g, b),
            ]
        }
        "rent_change" => vec![
            key("rent", &x.cat, &x.place, x.year),
            key("rent", &x.cat, &x.place, x.year - 1),
        ],
        "rent_relative" => vec![
            key("cpi", "rent", &x.place, x.year),
            key("cpi", "all", &x.place, x.year),
        ],
        "rent_inflation" => vec![
            key("cpi", "rent", &x.place, x.year),
            key("cpi", "rent", &x.place, x.year - 1),
        ],
        "starts_per_1000" => vec![
            key("starts", "total", &x.place, x.year),
            key("population", "", &x.place, x.year),
        ],
        "apartment_share" => vec![
            key("starts", "apartment", &x.place, x.year),
            key("starts", "total", &x.place, x.year),
        ],
        _ => unreachable!("unknown calculation"),
    }
}

/// Vintage, status and lineage of calculation `x` from its input rows.
fn trace(x: &mut Obs, rows: Vec<&Obs>) {
    let vintages: std::collections::BTreeSet<_> = rows
        .iter()
        .filter(|a| !a.vintage.is_empty())
        .map(|a| a.vintage.as_str())
        .collect();
    x.vintage = vintages.iter().copied().collect::<Vec<_>>().join(" / ");
    let flags: std::collections::BTreeSet<_> = rows
        .iter()
        .filter(|a| !a.status.is_empty())
        .map(|a| a.status.as_str())
        .collect();
    x.status = std::iter::once("derived")
        .chain(flags)
        .collect::<Vec<_>>()
        .join("; ");
    let comparability = if vintages.len() > 1 {
        "Inputs use different geography vintages; boundary changes may affect comparison."
    } else if rows.iter().any(|a| a.vintage.is_empty()) {
        "Geography vintage is unavailable for at least one input; comparability is not established."
    } else {
        "Inputs share a geography vintage; survey composition can still change."
    };
    x.lineage = Some(Lineage {
        transform: x.measure.clone(),
        comparability: format!("{comparability} Input intervals are not propagated."),
        inputs: rows
            .into_iter()
            .map(|a| Input {
                measure: a.measure.clone(),
                cat: a.cat.clone(),
                place: a.place.clone(),
                year: a.year,
                source: a.source.clone(),
                vintage: a.vintage.clone(),
                status: a.status.clone(),
            })
            .collect(),
    });
}

/// Series computed from published values. Nothing is filled where an input is missing.
fn derive(p: &[Place], o: &[Obs]) -> Vec<Obs> {
    let v = lookup(o);
    let pr: BTreeMap<&str, &str> = p.iter().map(|x| (x.id.as_str(), x.pr.as_str())).collect();
    let b = o
        .iter()
        .filter(|x| x.measure == "cpi" && x.cat == "all" && x.place == "can" && x.value.is_some())
        .map(|x| x.year)
        .max()
        .unwrap_or(2025);
    let mut d = Vec::new();
    for x in o {
        let Some(z) = x.value else { continue };
        match x.measure.as_str() {
            "rent" => derive_rent(&mut d, &v, &province(&pr, &x.place), b, x, z),
            "cpi" if x.cat == "rent" => derive_cpi_rent(&mut d, &v, x, z),
            "starts" if x.cat == "total" => derive_starts(&mut d, &v, x, z),
            _ => {}
        }
    }
    let inputs: BTreeMap<_, _> = o.iter().map(|x| (x.key(), x)).collect();
    for x in &mut d {
        let rows = input_keys(x, &pr, b).iter().map(|k| inputs[k]).collect();
        trace(x, rows);
    }
    d
}

fn median(mut z: Vec<f64>) -> Option<f64> {
    if z.is_empty() {
        return None;
    }
    z.sort_by(f64::total_cmp);
    let n = z.len();
    Some(if n % 2 == 1 {
        z[n / 2]
    } else {
        (z[n / 2 - 1] + z[n / 2]) / 2.0
    })
}

fn last_year(v: &V, m: &str, cat: &str, k: &str) -> Option<i32> {
    v.keys()
        .filter(|x| x.0 == m && x.1 == cat && x.2 == k)
        .map(|x| x.3)
        .max()
}

/// Headline numbers for the lead, computed here so the page never hand-types a figure.
fn facts(p: &[Place], o: &[Obs]) -> Facts {
    let v = lookup(o);
    let mut f = Facts::default();
    let lvl: BTreeMap<&str, &str> = p
        .iter()
        .map(|x| (x.id.as_str(), x.level.as_str()))
        .collect();
    let name: BTreeMap<&str, &str> = p.iter().map(|x| (x.id.as_str(), x.name.as_str())).collect();
    if let Some(y1) = last_year(&v, "cpi", "rent", "can") {
        let y0 = 2000;
        if let (Some(r0), Some(r1), Some(a0), Some(a1)) = (
            get(&v, "cpi", "rent", "can", y0),
            get(&v, "cpi", "rent", "can", y1),
            get(&v, "cpi", "all", "can", y0),
            get(&v, "cpi", "all", "can", y1),
        ) {
            f.cpi_rent = Some(CpiRent {
                from: y0,
                to: y1,
                rent_pct: 100.0 * (r1 / r0 - 1.0),
                all_pct: 100.0 * (a1 / a0 - 1.0),
            });
        }
    }
    // Real two-bedroom rent change in the typical metro area, same areas in both years.
    let metros: Vec<&str> = p
        .iter()
        .filter(|x| x.level == "metro")
        .map(|x| x.id.as_str())
        .collect();
    if let Some(y1) = v
        .keys()
        .filter(|x| x.0 == "rent_real" && x.1 == "2br")
        .map(|x| x.3)
        .max()
    {
        let y0 = y1 - 10;
        let z: Vec<f64> = metros
            .iter()
            .filter_map(|k| {
                Some(
                    100.0
                        * (get(&v, "rent_real", "2br", k, y1)?
                            / get(&v, "rent_real", "2br", k, y0)?
                            - 1.0),
                )
            })
            .collect();
        let n = z.len();
        if let Some(q) = median(z) {
            f.metro_real_rent = Some(MetroRent {
                from: y0,
                to: y1,
                median_pct: q,
                areas: n,
            });
        }
        let top = metros
            .iter()
            .filter_map(|k| Some((get(&v, "rent", "2br", k, y1)?, *k)))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((x, k)) = top {
            f.top_rent = Some(TopRent {
                year: y1,
                place: k.to_owned(),
                name: name[k].to_owned(),
                rent: x,
            });
        }
    }
    if let (Some(a), Some(b)) = (
        get(&v, "burden_history", "", "can", 2016),
        get(&v, "burden_history", "", "can", 2021),
    ) {
        f.burden = Some(Burden { y2016: a, y2021: b });
    }
    let cn: Vec<(i32, f64)> = v
        .iter()
        .filter(|x| x.0.0 == "core_need" && x.0.1 == "all" && x.0.2 == "can")
        .map(|x| (x.0.3, *x.1))
        .collect();
    if let (Some(a), Some(b)) = (cn.first(), cn.last()) {
        f.core_need = Some(CoreNeed {
            from: a.0,
            to: b.0,
            from_pct: a.1,
            to_pct: b.1,
        });
    }
    let vac: Vec<(i32, f64)> = v
        .iter()
        .filter(|x| x.0.0 == "vacancy" && x.0.2 == "agg-cma")
        .map(|x| (x.0.3, *x.1))
        .collect();
    if let Some(l) = vac.last() {
        let lo = vac
            .iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .copied()
            .unwrap_or(*l);
        f.vacancy = Some(Vacancy {
            year: l.0,
            pct: l.1,
            low_year: lo.0,
            low_pct: lo.1,
        });
    }
    // Communities with at least 5,000 renter households: rounding cannot drive the rank, and
    // student enclaves (Metro Vancouver A, the UBC lands, 63%) do not stand for a city.
    let top = v
        .iter()
        .filter(|x| x.0.0 == "burden" && lvl.get(x.0.2.as_str()) == Some(&"community"))
        .filter(|x| get(&v, "renter_households", "", &x.0.2, 2021).is_some_and(|n| n >= 5000.0))
        .max_by(|a, b| a.1.total_cmp(b.1));
    if let Some((k, x)) = top {
        f.top_community = Some(Community {
            place: k.2.clone(),
            name: name[k.2.as_str()].to_owned(),
            pct: *x,
        });
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pl(id: &str, pr: &str, level: &str) -> Place {
        serde_json::from_value(json!({"id": id, "name": id, "level": level, "pr": pr})).unwrap()
    }
    /// Real rent uses the province cpi and never fills gaps.
    #[test]
    fn real_rent_cpi() {
        let p = [
            pl("m-1", "35", "metro"),
            pl("pr-35", "35", "province"),
            pl("can", "", "country"),
        ];
        let o = vec![
            Obs::new("cpi", "all", "can", 2025, Some(100.0), "t"),
            Obs::new("cpi", "all", "pr-35", 2024, Some(80.0), "t"),
            Obs::new("cpi", "all", "pr-35", 2025, Some(100.0), "t"),
            Obs::new("rent", "2br", "m-1", 2023, Some(900.0), "t"),
            Obs::new("rent", "2br", "m-1", 2024, Some(1000.0), "t"),
            Obs::new("rent", "2br", "m-1", 2025, Some(1100.0), "t"),
        ];
        let d = derive(&p, &o);
        let real: Vec<_> = d
            .iter()
            .filter(|x| x.measure == "rent_real")
            .map(|x| (x.year, x.value.unwrap()))
            .collect();
        // 2023 has no provincial CPI: no real value rather than a borrowed one.
        assert_eq!(real, vec![(2024, 1250.0), (2025, 1100.0)]);
        let ch: Vec<_> = d
            .iter()
            .filter(|x| x.measure == "rent_change")
            .map(|x| x.year)
            .collect();
        assert_eq!(ch, vec![2024, 2025]);
    }
    /// Calculations retain flags and mark geography changes.
    #[test]
    fn change_lineage() {
        let p = [pl("m-1", "35", "metro")];
        let mut a = Obs::new("rent", "2br", "m-1", 2024, Some(1000.0), "survey");
        a.status = "D".into();
        a.vintage = "2016".into();
        let mut b = Obs::new("rent", "2br", "m-1", 2025, Some(900.0), "survey");
        b.status = "E".into();
        b.vintage = "2021".into();
        let d = derive(&p, &[a, b]);
        let x = d.iter().find(|x| x.measure == "rent_change").unwrap();
        assert!((x.value.unwrap() + 10.0).abs() < 1e-10);
        assert!(x.status.contains('D') && x.status.contains('E'));
        let l = x.lineage.as_ref().unwrap();
        assert_eq!(l.inputs.len(), 2);
        assert!(l.comparability.contains("different geography vintages"));
        assert_eq!(l.inputs[1].vintage, "2016");
        assert_eq!(l.inputs[0].source, "survey");
    }
    /// Headline calculations return typed quantities.
    #[test]
    fn headline_facts() {
        let p = [pl("can", "", "country")];
        let o = [
            Obs::new("cpi", "rent", "can", 2000, Some(100.0), "table"),
            Obs::new("cpi", "rent", "can", 2025, Some(150.0), "table"),
            Obs::new("cpi", "all", "can", 2000, Some(100.0), "table"),
            Obs::new("cpi", "all", "can", 2025, Some(120.0), "table"),
        ];
        let f = facts(&p, &o).cpi_rent.unwrap();
        assert_eq!((f.from, f.to), (2000, 2025));
        assert!((f.rent_pct - 50.0).abs() < 1e-10);
        assert!((f.all_pct - 20.0).abs() < 1e-10);
    }
    /// Median even and odd.
    #[test]
    fn median_even_odd() {
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(median(vec![]), None);
    }
}
