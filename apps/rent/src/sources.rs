//! Official table adapters. Each reads one cached StatCan table and returns observations.
//! Legend: t table; r registry; w row; k place id; v vintage; y year; x value; s status;
//! cat category within a measure; o observations; n count of resolved source conflicts.
use crate::{
    E,
    place::{Obs, Registry},
};
use statcan::{Row, Table};
use std::collections::BTreeMap;

/// Place id and geography vintage.
type Pid = (String, String);

/// Place for a row: DGUID when published, else a source-scoped name.
fn place(
    r: &mut Registry,
    w: &Row,
    scope: &str,
    level: &str,
    prio: u8,
) -> Option<(String, String)> {
    let d = w.get("DGUID");
    if d.is_empty() {
        Some((r.named(scope, w.get("GEO"), level), String::new()))
    } else {
        r.dguid(d, w.get("GEO"), prio)
    }
}

/// CMHC average rents, row and apartment structures of three or more units, by bedroom count.
pub fn rents(t: &mut Table, r: &mut Registry) -> Result<Vec<Obs>, E> {
    let id = t.id.clone();
    let mut o = Vec::new();
    t.each(|w| {
        if w.get("Type of structure") != "Row and apartment structures of three units and over" {
            return Ok(());
        }
        let cat = match w.get("Type of unit") {
            "Bachelor units" => "0br",
            "One bedroom units" => "1br",
            "Two bedroom units" => "2br",
            "Three bedroom units" => "3br",
            s => return Err(format!("unknown unit type {s}").into()),
        };
        if let Some(k) = place(r, w, "cmhc", "centre", 1) {
            o.push(Obs::published("rent", cat, &k, w.year()?, w.value()?, &id));
        }
        Ok(())
    })?;
    Ok(o)
}

/// CMHC vacancy, all bedroom sizes, metros (0130) then agglomerations of 50,000+ (0131).
/// Some metros appear in both tables; the metro table is kept and conflicts counted.
pub fn vacancy(ts: &mut [Table], r: &mut Registry) -> Result<(Vec<Obs>, usize), E> {
    let mut m: BTreeMap<(String, i32), Obs> = BTreeMap::new();
    let mut n = 0;
    for t in ts.iter_mut() {
        let id = t.id.clone();
        t.each(|w| {
            let g = w.get("GEO");
            let k = if g == "Census metropolitan areas" {
                r.name(
                    "agg-cma",
                    "All census metropolitan areas",
                    "aggregate",
                    "",
                    2,
                );
                ("agg-cma".to_owned(), String::new())
            } else if g.starts_with("All census agglomerations") {
                r.name(
                    "agg-ca",
                    "All census agglomerations of 50,000+",
                    "aggregate",
                    "",
                    2,
                );
                ("agg-ca".to_owned(), String::new())
            } else {
                match place(r, w, "cmhc", "centre", 1) {
                    Some(k) => k,
                    None => return Ok(()),
                }
            };
            let y = w.year()?;
            let b = Obs::published("vacancy", "", &k, y, w.value()?, &id);
            match m.get(&(k.0.clone(), y)) {
                Some(a) if a.value != b.value => n += 1,
                Some(_) => {}
                None => {
                    m.insert((k.0, y), b);
                }
            }
            Ok(())
        })?;
    }
    Ok((m.into_values().collect(), n))
}

/// Consumer Price Index, annual average, 2002=100.
pub fn cpi(t: &mut Table, r: &mut Registry) -> Result<Vec<Obs>, E> {
    let id = t.id.clone();
    let mut o = Vec::new();
    t.each(|w| {
        let cat = match w.get("Products and product groups") {
            "All-items" => "all",
            "Shelter" => "shelter",
            "Rented accommodation" => "rented",
            "Rent" => "rent",
            _ => return Ok(()),
        };
        if w.get("UOM") != "2002=100" {
            return Ok(());
        }
        if let Some(k) = place(r, w, "cpi", "centre", 1) {
            o.push(Obs::published("cpi", cat, &k, w.year()?, w.value()?, &id));
        }
        Ok(())
    })?;
    Ok(o)
}

/// Canadian Income Survey median after-tax income, constant dollars.
pub fn income(t: &mut Table, r: &mut Registry) -> Result<Vec<Obs>, E> {
    let id = t.id.clone();
    let mut o = Vec::new();
    t.each(|w| {
        if w.get("Income concept") != "Median after-tax income" {
            return Ok(());
        }
        let cat = match w.get("Economic family type") {
            "Economic families and persons not in an economic family" => "all",
            "Persons not in an economic family" => "unattached",
            "One-parent families" => "lone_parent",
            _ => return Ok(()),
        };
        if let Some(k) = place(r, w, "cis", "centre", 1) {
            o.push(Obs::published(
                "income",
                cat,
                &k,
                w.year()?,
                w.value()?,
                &id,
            ));
        }
        Ok(())
    })?;
    Ok(o)
}

/// Population on July 1; provinces from 1971, metros and agglomerations from 2001.
pub fn population(t: &mut Table, r: &mut Registry) -> Result<Vec<Obs>, E> {
    let mut o = Vec::new();
    let id = t.id.clone();
    t.each(|w| {
        if !w.get("Gender").starts_with("Total") || w.get("Age group") != "All ages" {
            return Ok(());
        }
        // Unlabelled groupings ("All census agglomerations, Ontario") carry no DGUID.
        if w.get("DGUID").is_empty() {
            return Ok(());
        }
        if let Some(k) = r.dguid(w.get("DGUID"), w.get("GEO"), 1) {
            o.push(Obs::published(
                "population",
                "",
                &k,
                w.year()?,
                w.value()?,
                &id,
            ));
        }
        Ok(())
    })?;
    Ok(o)
}

/// CMHC housing starts by dwelling type and total completions.
pub fn starts(t: &mut Table, r: &mut Registry) -> Result<Vec<Obs>, E> {
    let id = t.id.clone();
    let mut o = Vec::new();
    t.each(|w| {
        let cat = match w.get("Type of unit") {
            "Total units" => "total",
            "Single-detached" => "single",
            "Semi-detached" => "semi",
            "Row" => "row",
            "Apartment and other unit types" => "apartment",
            _ => return Ok(()),
        };
        let m = match w.get("Housing estimates") {
            "Housing starts" => "starts",
            "Housing completions" if cat == "total" => "completions",
            _ => return Ok(()),
        };
        if let Some(k) = place(r, w, "cmhc", "centre", 1) {
            o.push(Obs::published(m, cat, &k, w.year()?, w.value()?, &id));
        }
        Ok(())
    })?;
    Ok(o)
}

fn tenure(s: &str) -> Option<&'static str> {
    match s {
        "Renter" => Some("all"),
        "Renter in social and affordable housing" => Some("social"),
        "Renter not in social and affordable housing" => Some("market"),
        _ => None,
    }
}

const SIZES: [(&str, &str); 4] = [
    ("Large urban population centres", "large"),
    ("Medium population centres", "medium"),
    ("Small population centres", "small"),
    ("Rural areas", "rural"),
];

/// Threshold combinations of table 0086 and their categories.
const DIMS: [(&str, &str); 7] = [
    ("Below affordability threshold only", "afford"),
    ("Below suitability threshold only", "suit"),
    ("Below adequacy threshold only", "adeq"),
    (
        "Below affordability and suitability thresholds",
        "afford_suit",
    ),
    ("Below affordability and adequacy thresholds", "afford_adeq"),
    ("Below suitability and adequacy thresholds", "suit_adeq"),
    (
        "Below affordability, suitability and adequacy thresholds",
        "all3",
    ),
];

/// Measure and category of a row: tenure for table 0085; threshold combination, renters only, for 0086.
fn chs_measure(id: &str, ten: &str, w: &Row) -> Option<(&'static str, String)> {
    if id == "46100085" {
        return Some(("core_need", ten.to_owned()));
    }
    if ten != "all" {
        return None;
    }
    let (_, c) = DIMS
        .into_iter()
        .find(|d| d.0 == w.get("Core housing need"))?;
    Some(("core_need_dims", c.to_owned()))
}

/// Position of a statistic: 0 estimate, 1 lower and 2 upper bound of the 95% interval.
fn slot(stat: &str) -> Option<u8> {
    match stat {
        "Percentage of households in core housing need" | "Percentage of households" => Some(0),
        "Low 95% confidence interval, percentage of households" => Some(1),
        "High 95% confidence interval, percentage of households" => Some(2),
        _ => None,
    }
}

/// Population-centre size group of a row without DGUID, by province or nationally
/// ("Total, rural areas"), with its place.
fn size_group(g: &str) -> Result<Option<(&'static str, Pid)>, E> {
    let Some((name, size)) = SIZES
        .into_iter()
        .find(|(n, _)| g.starts_with(n) || g.eq_ignore_ascii_case(&format!("Total, {n}")))
    else {
        return Ok(None);
    };
    let k = if g.starts_with("Total") {
        "can".to_owned()
    } else {
        match crate::place::province_of(g) {
            Some(pr) => format!("pr-{pr}"),
            None => return Err(format!("CHS group without province: {g} ({name})").into()),
        }
    };
    Ok(Some((size, (k, "2021".to_owned()))))
}

/// Canadian Housing Survey: renters in core housing need with 95% intervals (0085) and the
/// thresholds they fall below (0086). Provinces only; territories are surveyed separately.
pub fn chs(t: &mut Table, r: &mut Registry) -> Result<Vec<Obs>, E> {
    let mut m: BTreeMap<(String, String, String, i32), Obs> = BTreeMap::new();
    let id = t.id.clone();
    t.each(|w| {
        let Some(ten) = tenure(
            w.get("Tenure including first-time homebuyer and social and affordable housing status"),
        ) else {
            return Ok(());
        };
        let Some((measure, cat)) = chs_measure(&id, ten, w) else {
            return Ok(());
        };
        let stat = w.get("Core housing need statistics").to_owned() + w.get("Statistics");
        let Some(slot) = slot(&stat) else {
            return Ok(());
        };
        let g = w.get("GEO");
        let (measure, cat, k) = if w.get("DGUID").is_empty() {
            if measure != "core_need" || ten != "all" {
                return Ok(());
            }
            let Some((size, k)) = size_group(g)? else {
                return Ok(());
            };
            ("core_need_size", size.to_string(), k)
        } else {
            let Some(k) = r.dguid(w.get("DGUID"), g, 1) else {
                return Ok(());
            };
            (measure, cat, k)
        };
        let y = w.year()?;
        let x = w.value()?;
        let e = m
            .entry((measure.to_owned(), cat.clone(), k.0.clone(), y))
            .or_insert_with(|| Obs::published(measure, &cat, &k, y, (None, String::new()), &id));
        match slot {
            0 => {
                e.value = x.0;
                e.status = x.1;
            }
            1 => e.lower = x.0,
            _ => e.upper = x.0,
        }
        Ok(())
    })?;
    Ok(m.into_values().collect())
}
#[cfg(test)]
mod tests {
    /// Tenure labels.
    #[test]
    fn tenure_labels() {
        assert_eq!(super::tenure("Renter"), Some("all"));
        assert_eq!(super::tenure("Owner"), None);
    }
}
