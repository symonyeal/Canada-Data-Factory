//! canada: command-line access to a session.
//!
//! Exit codes: 0 complete, 2 invalid query, 3 incomplete, 4 unavailable, 5 integrity failure.
//! Results go to stdout; diagnostics go to stderr.
use crate::{
    Error, R, health, protocols, py, registry,
    session::{COLUMNS, Series, Session, query},
};
use serde_json::{Value, json};
use std::{collections::HashMap, io::Write, path::Path, time::Instant};

const USAGE: &str = "usage: canada [--home HOME] [--policy {prefer_fresh,allow_stale,offline}] \
{search,describe,fetch,explain,replay,diff,trace,call,status,sql,import,tables,drop,gc} ...";
const SOURCES: [&str; 10] = [
    "dpd", "cnf", "ckan", "geomet", "parl", "socrata", "wfs", "wds", "valet", "recalls",
];

/// Parsed arguments of one command: positionals in order, options by name, trailing `key=value` pairs.
struct Args {
    pos: Vec<String>,
    opt: HashMap<String, String>,
    rest: Vec<String>,
}

impl Args {
    fn get(&self, k: &str) -> &str {
        self.opt.get(k).map_or("", String::as_str)
    }
}

/// argparse-like parsing: `names` positionals, then `rest` (if allowed) for `key=value` items; options are
/// (name, default, choices); a default of None makes the option required.
fn parse(
    argv: &[String],
    names: &[&str],
    rest: bool,
    opts: &[(&str, Option<&str>, &[&str])],
) -> R<Args> {
    let mut a = Args {
        pos: vec![],
        opt: HashMap::new(),
        rest: vec![],
    };
    let mut i = 0;
    while i < argv.len() {
        let x = &argv[i];
        if let Some(name) = x.strip_prefix("--") {
            let (name, val) = match name.split_once('=') {
                Some((n, v)) => (n.to_string(), v.to_string()),
                None => {
                    i += 1;
                    (
                        name.to_string(),
                        argv.get(i).cloned().ok_or_else(|| {
                            usage(&format!("argument --{name}: expected one argument"))
                        })?,
                    )
                }
            };
            let Some((_, _, choices)) = opts.iter().find(|o| o.0 == name) else {
                return Err(usage(&format!("unrecognized arguments: --{name}")));
            };
            if !choices.is_empty() && !choices.contains(&val.as_str()) {
                return Err(usage(&format!(
                    "argument --{name}: invalid choice: '{val}' (choose from {})",
                    choices.join(", ")
                )));
            }
            a.opt.insert(name, val);
        } else if a.pos.len() < names.len() {
            a.pos.push(x.clone());
        } else if rest && x.contains('=') && !x.starts_with('-') {
            a.rest.push(x.clone());
        } else {
            return Err(usage(&format!("unrecognized arguments: {x}")));
        }
        i += 1;
    }
    if a.pos.len() < names.len() {
        return Err(usage(&format!(
            "the following arguments are required: {}",
            names[a.pos.len()..].join(", ")
        )));
    }
    for (name, default, _) in opts {
        if !a.opt.contains_key(*name) {
            match default {
                Some(d) => a.opt.insert(name.to_string(), d.to_string()),
                None => {
                    return Err(usage(&format!(
                        "the following arguments are required: --{name}"
                    )));
                }
            };
        }
    }
    Ok(a)
}

fn usage(m: &str) -> Error {
    Error::Invalid(format!("{USAGE}\ncanada: error: {m}"))
}

fn emit_json(out: &mut dyn Write, v: &Value) -> R<()> {
    writeln!(out, "{}", py::dumps(v, false, false, Some(1)))?;
    Ok(())
}

/// CSV as Python's csv.writer writes it: minimal quoting, `\n` line ends, None as an empty field.
fn emit_csv(out: &mut dyn Write, header: &[String], rows: &[Vec<Option<String>>]) -> R<()> {
    let mut w = csv::WriterBuilder::new()
        .terminator(csv::Terminator::Any(b'\n'))
        .from_writer(vec![]);
    w.write_record(header)?;
    for r in rows {
        w.write_record(r.iter().map(|x| x.as_deref().unwrap_or("")))?;
    }
    out.write_all(&w.into_inner().map_err(|e| Error::Io(e.to_string()))?)?;
    Ok(())
}

/// Run `canada` with `argv` (without the program name); returns the exit code.
pub fn main(argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match run(argv, out, err) {
        Ok(code) => code,
        Err(e) => {
            match &e {
                Error::Invalid(m) if m.starts_with(USAGE) => {
                    let _ = writeln!(err, "{m}");
                }
                _ => {
                    let _ = writeln!(err, "canada: {}: {e}", e.kind());
                }
            }
            if let Error::Incomplete(_, missing) = &e {
                let _ = writeln!(
                    err,
                    "{}",
                    py::dumps(&json!({"missing": missing}), false, true, None)
                );
            }
            e.code()
        }
    }
}

fn run(argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> R<i32> {
    let (mut home, mut policy, mut i) = (None, "prefer_fresh".to_string(), 0);
    while i < argv.len() && argv[i].starts_with("--") {
        let (k, v) = match argv[i].split_once('=') {
            Some((k, v)) => (k.to_string(), v.to_string()),
            None => {
                i += 1;
                (
                    argv[i - 1].clone(),
                    argv.get(i).cloned().ok_or_else(|| {
                        usage(&format!("argument {}: expected one argument", argv[i - 1]))
                    })?,
                )
            }
        };
        match k.as_str() {
            "--home" => home = Some(v),
            "--policy" if crate::session::POLICIES.contains(&v.as_str()) => policy = v,
            "--policy" => return Err(usage(&format!("argument --policy: invalid choice: '{v}'"))),
            _ => return Err(usage(&format!("unrecognized arguments: {k}"))),
        }
        i += 1;
    }
    let Some(cmd) = argv.get(i) else {
        return Err(usage("the following arguments are required: cmd"));
    };
    let argv = &argv[i + 1..];
    let fmt: &[(&str, Option<&str>, &[&str])] = &[("format", Some("csv"), &["csv", "json"])];
    if cmd == "search" {
        let a = parse(
            argv,
            &["text"],
            false,
            &[("lang", Some("en"), &["en", "fr"])],
        )?;
        emit_json(out, &json!(registry::search(&a.pos[0], a.get("lang"))))?;
        return Ok(0);
    }
    if cmd == "describe" {
        let a = parse(argv, &["dataset"], false, &[])?;
        emit_json(out, &registry::get(&a.pos[0])?.json())?;
        return Ok(0);
    }
    let a = match cmd.as_str() {
        "fetch" | "explain" => parse(
            argv,
            &["dataset"],
            false,
            &[
                ("series", None, &[]),
                ("from", None, &[]),
                ("to", None, &[]),
                ("format", Some("csv"), &["csv", "json"]),
                ("pin", Some(""), &[]),
            ],
        )?,
        "replay" => parse(argv, &["pin"], false, fmt)?,
        "diff" => parse(argv, &["pin"], false, &[("against", Some("latest"), &[])])?,
        "trace" => parse(
            argv,
            &["start"],
            false,
            &[
                ("via", Some("scope,registered_product"), &[]),
                ("depth", Some("2"), &[]),
            ],
        )?,
        "call" => parse(
            argv,
            &["source", "target"],
            true,
            &[("portal", Some("federal"), &[]), ("cap", Some("1000"), &[])],
        )?,
        "status" | "tables" | "gc" => parse(argv, &[], false, &[])?,
        "sql" => parse(argv, &["query"], false, &[])?,
        "import" => parse(argv, &["name", "file"], false, &[])?,
        "drop" => parse(argv, &["name"], false, &[])?,
        c => return Err(usage(&format!("argument cmd: invalid choice: '{c}'"))),
    };
    let home = home.unwrap_or_else(|| "default".into());
    let hp = Path::new(&home);
    let name = hp
        .file_name()
        .map_or(home.clone(), |n| n.to_string_lossy().into_owned());
    let root = (hp.components().count() > 1).then(|| hp.parent().unwrap());
    let ca = Session::open(&name, &policy, root)?;
    command(&ca, cmd, &a, out, err)
}

fn int(s: &str, name: &str) -> R<usize> {
    s.parse()
        .map_err(|_| usage(&format!("argument --{name}: invalid int value: '{s}'")))
}

fn command(ca: &Session, cmd: &str, a: &Args, out: &mut dyn Write, err: &mut dyn Write) -> R<i32> {
    let header: Vec<String> = COLUMNS.iter().map(|c| c.to_string()).collect();
    let table = |f: &crate::session::Fetched, out: &mut dyn Write, format: &str| -> R<()> {
        if format == "csv" {
            emit_csv(
                out,
                &header,
                &f.rows()
                    .into_iter()
                    .map(|(s, d, v, st)| vec![Some(s), Some(d), v, st])
                    .collect::<Vec<_>>(),
            )
        } else {
            emit_json(out, &json!(f.records()))
        }
    };
    match cmd {
        "fetch" | "explain" => {
            let ser: Vec<&str> = a
                .get("series")
                .split(',')
                .filter(|x| !x.is_empty())
                .collect();
            let r = Series::new(&a.pos[0], &ser, a.get("from"), a.get("to"));
            if cmd == "explain" {
                emit_json(out, &ca.explain(&[r])?)?;
                return Ok(0);
            }
            let t0 = Instant::now();
            let res = ca.fetch(&[r], None)?.remove(0);
            if !a.get("pin").is_empty() {
                ca.pin(a.get("pin"), &res)?;
            }
            table(&res, out, a.get("format"))?;
            writeln!(
                err,
                "{} rows, {} remote request(s), {}, {:.3}s",
                res.obs.len(),
                res.requests,
                res.decision,
                t0.elapsed().as_secs_f64()
            )?;
            for w in &res.warnings {
                writeln!(err, "warning: {w}")?;
            }
        }
        "replay" => table(&ca.replay(&a.pos[0])?, out, a.get("format"))?,
        "diff" => emit_json(out, &ca.diff(&a.pos[0], a.get("against"))?)?,
        "trace" => {
            let via: Vec<&str> = a.get("via").split(',').collect();
            let t = ca.trace(&a.pos[0], &via, int(a.get("depth"), "depth")?, 1000)?;
            writeln!(out, "{}", t.evidence())?;
        }
        "status" => {
            let q = |s: &str| -> R<Value> { Ok(json!(ca.store.q(s, [])?)) };
            emit_json(
                out,
                &json!({
                "partitions": q("select dataset, count(*), sum(rows) from partition group by dataset")?,
                "last_runs": q("select datetime(at,'unixepoch'), decision, requests, bytes, status from run order by id desc limit 10")?,
                "pins": q("select name, datetime(created_at,'unixepoch') from pin")?,
                "revisions": ca.store.q("select count(*) from revision", [])?[0][0],
                "assertions": q("select type, count(*) from assertion where superseded_by is null group by type")?}),
            )?;
        }
        "sql" => {
            let (cols, rows) = query(&ca.sql()?, &a.pos[0])?;
            emit_csv(
                out,
                &cols,
                &rows
                    .into_iter()
                    .map(|r| r.into_iter().map(Some).collect())
                    .collect::<Vec<_>>(),
            )?;
        }
        "import" => ca.import_table(&a.pos[0], Path::new(&a.pos[1]))?,
        "tables" => emit_json(out, &json!(ca.tables()?))?,
        "gc" => writeln!(err, "{} bytes freed", ca.store.gc()?)?,
        "drop" => ca.drop_table(&a.pos[0])?,
        "call" => return call(ca, a, out, err),
        _ => unreachable!(),
    }
    Ok(0)
}

fn call(ca: &Session, a: &Args, out: &mut dyn Write, err: &mut dyn Write) -> R<i32> {
    let (src, tgt) = (a.pos[0].as_str(), a.pos[1].as_str());
    if !SOURCES.contains(&src) {
        return Err(usage(&format!(
            "argument source: invalid choice: '{src}' (choose from {})",
            SOURCES.join(", ")
        )));
    }
    let cap = int(a.get("cap"), "cap")?;
    let mut params: Vec<(String, String)> = vec![];
    for x in &a.rest {
        let (k, v) = x.split_once('=').unwrap();
        match params.iter_mut().find(|p| p.0 == k) {
            Some(p) => p.1 = v.into(),
            None => params.push((k.into(), v.into())),
        }
    }
    let take = |params: &mut Vec<(String, String)>, k: &str| {
        params
            .iter()
            .position(|p| p.0 == k)
            .map(|i| params.remove(i).1)
    };
    // page size for paged readers
    let size = match take(&mut params, "limit") {
        Some(v) => int(&v, "limit")?,
        None => cap.min(500),
    };
    let paged = match src {
        "geomet" => Some(ca.pages(
            "eccc.geomet",
            &protocols::ogc_url(tgt, size, &params),
            &protocols::ogc_parse,
            cap,
        )?),
        "parl" => Some(ca.pages(
            "openparliament",
            &protocols::parl_url(tgt, size, &params),
            &protocols::parl_parse,
            cap,
        )?),
        "socrata" => Some(ca.pages(
            "ns.socrata",
            &protocols::socrata_url(tgt, size, &params),
            &protocols::socrata_parse(size),
            cap,
        )?),
        "wfs" => Some(ca.pages(
            "bc.wfs",
            &protocols::wfs_url(tgt, size, &params),
            &protocols::wfs_parse(size),
            cap,
        )?),
        _ => None,
    };
    let v = match (src, paged) {
        (_, Some((items, complete))) => {
            writeln!(
                err,
                "{} items, {}",
                items.len(),
                if complete {
                    "complete"
                } else {
                    "truncated at --cap"
                }
            )?;
            if !complete && ca.policy == "offline" {
                return Ok(3);
            }
            json!(items)
        }
        ("dpd", _) => ca.call("hc.dpd", &health::dpd_url(tgt, &params)?, None)?,
        ("cnf", _) => ca.call("hc.cnf", &health::cnf_url(tgt, &params)?, None)?,
        ("ckan", _) => protocols::ckan_result(&ca.call(
            &format!("ckan.{}", a.get("portal")),
            &protocols::ckan_url(a.get("portal"), tgt, &params)?,
            None,
        )?)?,
        ("wds", _) => {
            let body = take(&mut params, "json")
                .map(|j| serde_json::from_str::<Value>(&j))
                .transpose()?;
            ca.call(
                "statcan.cube",
                &format!("https://www150.statcan.gc.ca/t1/wds/rest/{tgt}"),
                body.as_ref(),
            )?
        }
        ("valet", _) => ca.call(
            "boc.valet",
            &format!(
                "https://www.bankofcanada.ca/valet/{}/json",
                tgt.trim_matches('/')
            ),
            None,
        )?,
        _ => {
            if tgt != "export" {
                return Err(Error::Invalid(
                    "recalls call supports target 'export'".into(),
                ));
            }
            let rows = ca.call("hc.recalls", health::EXPORT, None)?;
            let keep = |r: &Value| {
                params.iter().all(|(k, v)| {
                    py::str(r.get(k).unwrap_or(&json!("")))
                        .to_lowercase()
                        .contains(&v.to_lowercase())
                })
            };
            json!(
                rows.as_array()
                    .into_iter()
                    .flatten()
                    .filter(|r| keep(r))
                    .collect::<Vec<_>>()
            )
        }
    };
    emit_json(out, &v)?;
    Ok(0)
}
