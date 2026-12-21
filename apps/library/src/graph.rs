//! Typed hypergraph of source assertions, stored as relational rows in the manifest.
//!
//! An assertion is one statement with named participants (a hyperedge). Its fact key comes from the type and the
//! source's natural key; its version id hashes the fact key, payload and rule version, so reloading identical
//! evidence is idempotent and a changed payload supersedes the previous version without deleting it.
//!
//! Entities are namespaced strings: recall:RA-81816, din:02510375, lot:02510375/XQ3025001A, dpd:99960. A lot is
//! namespaced by its market authorization because lot codes are only unique within a manufacturer's product.
use crate::{Error, R, py, sha256, store::Store};
use rusqlite::params;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashSet};

pub const RULE: &str = "1";

pub const SCHEMA: &str = "
create table if not exists assertion(version text primary key, fact_key text, type text, attrs text,
    recorded_at real, superseded_by text);
create index if not exists assertion_fact on assertion(fact_key);
create table if not exists participant(version text, role text, ordinal integer, entity text,
    primary key(version, role, ordinal));
create index if not exists participant_entity on participant(entity, version);
create table if not exists evidence(version text, blob text, url text, locator text, retrieved_at real, method text);
";

/// Roles of each assertion type with their (min, max) multiplicity.
fn spec(t: &str) -> Option<&'static [(&'static str, usize, usize)]> {
    match t {
        "scope" => Some(&[("notice", 1, 1), ("product", 1, 1), ("lot", 0, 1)]),
        "registered_product" => Some(&[("product", 1, 1), ("drug_code", 1, 1)]),
        _ => None,
    }
}

/// Where an assertion's statement was read.
pub struct Evidence<'a> {
    pub blob: &'a str,
    pub url: &'a str,
    pub locator: &'a str,
    pub retrieved_at: f64,
    pub method: &'a str,
}

/// Record an assertion version; returns its version id. Participant ordinals follow list order within a role.
pub fn assert(
    s: &Store,
    t: &str,
    fact_key: &str,
    participants: &[(String, String)],
    attrs: &Map<String, Value>,
    ev: &Evidence,
    now: f64,
) -> R<String> {
    let sp = spec(t).ok_or_else(|| Error::Invalid(format!("unknown assertion type '{t}'")))?;
    let count = |r: &str| participants.iter().filter(|(x, _)| x == r).count();
    let mut bad: Vec<&str> = sp
        .iter()
        .filter(|(r, lo, hi)| !(lo..=hi).contains(&&count(r)))
        .map(|x| x.0)
        .collect();
    bad.extend(
        participants
            .iter()
            .filter(|(r, _)| !sp.iter().any(|x| x.0 == r))
            .map(|x| x.0.as_str()),
    );
    if !bad.is_empty() {
        return Err(Error::Invalid(format!(
            "{t} assertion {fact_key} violates role multiplicity: {bad:?}"
        )));
    }
    let mut sorted = participants.to_vec();
    sorted.sort();
    let payload = json!([
        t,
        fact_key,
        sorted
            .iter()
            .map(|(r, e)| json!([r, e]))
            .collect::<Vec<_>>(),
        attrs,
        RULE
    ]);
    let version = sha256(py::key(&payload).as_bytes())[..32].to_string();
    let mut db = s.db.lock().unwrap();
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let exists = tx
        .query_row(
            "select 1 from assertion where version=?",
            [&version],
            |_| Ok(()),
        )
        .is_ok();
    if !exists {
        tx.execute(
            "update assertion set superseded_by=? where fact_key=? and superseded_by is null",
            params![version, fact_key],
        )?;
        tx.execute(
            "insert into assertion values (?,?,?,?,?,null)",
            params![
                version,
                fact_key,
                t,
                py::key(&Value::Object(attrs.clone())),
                now
            ],
        )?;
        let mut seen = std::collections::HashMap::<&str, i64>::new();
        for (role, ent) in participants {
            let o = seen.entry(role).and_modify(|x| *x += 1).or_insert(0);
            tx.execute(
                "insert into participant values (?,?,?,?)",
                params![version, role, *o, ent],
            )?;
        }
    }
    let have = tx
        .query_row(
            "select 1 from evidence where version=? and blob=? and locator=?",
            params![version, ev.blob, ev.locator],
            |_| Ok(()),
        )
        .is_ok();
    if !have {
        tx.execute(
            "insert into evidence values (?,?,?,?,?,?)",
            params![
                version,
                ev.blob,
                ev.url,
                ev.locator,
                ev.retrieved_at,
                ev.method
            ],
        )?;
    }
    tx.commit()?;
    Ok(version)
}

fn marks(n: usize) -> String {
    vec!["?"; n].join(",")
}

fn args<'a>(first: &'a str, types: &'a [&'a str]) -> impl rusqlite::Params + 'a {
    rusqlite::params_from_iter(std::iter::once(first).chain(types.iter().copied()))
}

/// Current assertion versions of the given types with `entity` as a participant.
pub fn touching(s: &Store, entity: &str, types: &[&str]) -> R<Vec<String>> {
    let sql = format!(
        "select distinct a.version from participant p join assertion a on a.version=p.version \
                       where p.entity=? and a.superseded_by is null and a.type in ({}) order by a.version",
        marks(types.len())
    );
    Ok(s.q(&sql, args(entity, types))?
        .into_iter()
        .filter_map(|r| r[0].as_str().map(String::from))
        .collect())
}

pub fn degree(s: &Store, entity: &str, types: &[&str]) -> R<i64> {
    let sql = format!(
        "select count(*) from participant p join assertion a on a.version=p.version where p.entity=? \
                       and a.superseded_by is null and a.type in ({})",
        marks(types.len())
    );
    Ok(s.q(&sql, args(entity, types))?[0][0].as_i64().unwrap_or(0))
}

/// One assertion with its participants (by role, then ordinal) and evidence.
pub fn assertion(s: &Store, version: &str) -> R<Value> {
    let a = s.q(
        "select fact_key, type, attrs, recorded_at, superseded_by from assertion where version=?",
        params![version],
    )?;
    let a = a
        .first()
        .ok_or_else(|| Error::Integrity(format!("assertion {version} is missing")))?;
    let parts = s.q(
        "select role, ordinal, entity from participant where version=? order by role, ordinal",
        params![version],
    )?;
    let ev = s.q(
        "select blob, url, locator, retrieved_at, method from evidence where version=?",
        params![version],
    )?;
    let attrs: Value = serde_json::from_str(a[2].as_str().unwrap_or("{}"))?;
    Ok(
        json!({"version": version, "fact_key": a[0], "type": a[1], "attrs": attrs, "recorded_at": a[3],
              "superseded_by": a[4],
              "participants": parts.iter().map(|p| json!({"role": p[0], "entity": p[2]})).collect::<Vec<_>>(),
              "evidence": ev.iter().map(|e| json!({"blob": e[0], "url": e[1], "locator": e[2], "retrieved_at": e[3],
                                                   "method": e[4]})).collect::<Vec<_>>()}),
    )
}

/// Whole assertions reachable from `start` through assertions of types `via`, at most `depth` hops.
///
/// `expand(entity)` may load missing evidence before an entity is expanded. An entity other than `start` with more
/// than `max_degree` current assertions is a hub: it is added to `blocked` and not expanded (the 2026-12-16 layout
/// benchmark: an unblocked hub made the SQLite two-hop query take 15 s at a million assertions). Returns
/// (assertions, truncated), truncated when `limit` stopped the walk; a hop is never split.
#[allow(clippy::too_many_arguments)]
pub fn trace(
    s: &Store,
    start: &str,
    via: &[&str],
    depth: usize,
    limit: usize,
    expand: &mut dyn FnMut(&str) -> R<()>,
    max_degree: i64,
    blocked: &mut BTreeSet<String>,
) -> R<(Vec<Value>, bool)> {
    let (mut seen_v, mut seen_e) = (HashSet::new(), HashSet::from([start.to_string()]));
    let (mut frontier, mut out) = (vec![start.to_string()], vec![]);
    for _ in 0..depth {
        let mut next = vec![];
        for e in &frontier {
            expand(e)?;
            if e != start && degree(s, e, via)? > max_degree {
                blocked.insert(e.clone());
                continue;
            }
            for v in touching(s, e, via)? {
                if !seen_v.insert(v.clone()) {
                    continue;
                }
                let a = assertion(s, &v)?;
                for p in a["participants"].as_array().into_iter().flatten() {
                    let ent = p["entity"].as_str().unwrap_or("").to_string();
                    if seen_e.insert(ent.clone()) {
                        next.push(ent);
                    }
                }
                out.push(a);
            }
        }
        if out.len() >= limit {
            return Ok((out, true));
        }
        frontier = next;
    }
    Ok((out, false))
}
