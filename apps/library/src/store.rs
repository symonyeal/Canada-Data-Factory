//! Local store: one SQLite manifest, content-addressed raw blobs and immutable Zstandard Parquet partitions.
//!
//! Layout under root:
//!     manifest.sqlite                 runs, blobs, partitions, coverage, pins, revisions, responses, graph, user tables
//!     blobs/<aa>/<sha256>             raw response bytes, written once
//!     parts/<dataset>/<sha256>.parquet
//!
//! A partition becomes visible only in the manifest transaction that records it, after its file is complete and
//! renamed, so an interrupted write leaves the previous state queryable. [`Store::gc`] removes files nothing
//! references.
//!
//! Observation partitions share one schema: series, ref_date (ISO date as published), value (exact decimal text,
//! null when the publisher withheld it) and status (publisher status or symbol codes, null when none).
use crate::{Error, R, graph, py, series::Row, sha256, transport::Response};
use chrono::{Days, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter, types::ValueRef};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, atomic::AtomicBool},
};

const SCHEMA: &str = r#"
pragma journal_mode=wal;
create table if not exists blob(sha256 text primary key, url text, bytes integer, content_type text, fetched_at real);
create table if not exists partition(id integer primary key, dataset text, path text, sha256 text, rows integer,
    blob text, adapter text, created_at real);
create table if not exists coverage(dataset text, series text, start text, "end" text, partition integer,
    fetched_at real);
create index if not exists coverage_key on coverage(dataset, series);
create table if not exists revision(dataset text, series text, ref_date text, old text, new text,
    old_partition integer, new_partition integer, detected_at real);
create table if not exists response(key text primary key, dataset text, url text, blob text, fetched_at real);
create table if not exists pin(name text primary key, request text, created_at real);
create table if not exists pin_partition(name text, partition integer, sha256 text);
create table if not exists run(id integer primary key, at real, request text, decision text, requests integer,
    bytes integer, status text, detail text);
create table if not exists lease(key text primary key, owner text, expires real);
create table if not exists user_table(name text primary key, path text, sha256 text, rows integer, created_at real);
"#;

/// One stored observation and the partition it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Obs {
    pub series: String,
    pub ref_date: String,
    pub value: Option<String>,
    pub status: Option<String>,
    pub partition: i64,
}

pub struct Store {
    pub root: PathBuf,
    pub db: Mutex<Connection>,
    duck: Mutex<Option<duckdb::Connection>>,
    /// Test hook: fail after the partition file is renamed and before the manifest commit.
    pub fail_before_commit: AtomicBool,
}

/// A SQLite value as JSON.
pub fn json_of(v: ValueRef) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
        ValueRef::Blob(b) => json!(String::from_utf8_lossy(b)),
    }
}

/// SQL string literal.
pub fn lit(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

impl Store {
    pub fn open(root: &Path) -> R<Self> {
        fs::create_dir_all(root.join("blobs"))?;
        fs::create_dir_all(root.join("parts"))?;
        let db = Connection::open(root.join("manifest.sqlite"))?;
        db.busy_timeout(std::time::Duration::from_secs(30))?;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(graph::SCHEMA)?;
        Ok(Store {
            root: root.into(),
            db: Mutex::new(db),
            duck: Mutex::default(),
            fail_before_commit: AtomicBool::new(false),
        })
    }

    /// Rows of a query as JSON arrays.
    pub fn q(&self, sql: &str, args: impl rusqlite::Params) -> R<Vec<Vec<Value>>> {
        let db = self.db.lock().unwrap();
        let mut st = db.prepare(sql)?;
        let n = st.column_count();
        let rows = st.query_map(args, |r| {
            (0..n).map(|i| Ok(json_of(r.get_ref(i)?))).collect()
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn exec(&self, sql: &str, args: impl rusqlite::Params) -> R<usize> {
        Ok(self.db.lock().unwrap().execute(sql, args)?)
    }

    /// The in-memory DuckDB engine that writes and reads Parquet.
    pub fn duck<T>(&self, f: impl FnOnce(&duckdb::Connection) -> R<T>) -> R<T> {
        let mut g = self.duck.lock().unwrap();
        if g.is_none() {
            *g = Some(duckdb::Connection::open_in_memory()?);
        }
        f(g.as_ref().unwrap())
    }

    // ---- raw bytes -------------------------------------------------------------------------------------------
    fn blob_path(&self, h: &str) -> PathBuf {
        self.root.join("blobs").join(&h[..2]).join(h)
    }

    pub fn put_blob(&self, r: &Response) -> R<String> {
        let h = r.sha256();
        let p = self.blob_path(&h);
        if !p.exists() {
            atomic_write(&p, &r.body)?;
        }
        self.exec(
            "insert or ignore into blob values (?,?,?,?,?)",
            params![h, r.url, r.body.len() as i64, r.content_type, r.fetched_at],
        )?;
        Ok(h)
    }

    pub fn blob(&self, h: &str) -> R<Vec<u8>> {
        let b = fs::read(self.blob_path(h))
            .map_err(|_| Error::Integrity(format!("missing blob {h}")))?;
        if sha256(&b) != h {
            return Err(Error::Integrity(format!(
                "blob {h} does not match its hash"
            )));
        }
        Ok(b)
    }

    // ---- cached responses for small JSON and HTML lookups ---------------------------------------------------
    /// (blob hash, fresh) for a cached call at time `now`, or None.
    pub fn response(&self, key: &str, max_age: f64, now: f64) -> R<Option<(String, bool)>> {
        let db = self.db.lock().unwrap();
        let r = db
            .query_row(
                "select blob, fetched_at from response where key=?",
                [key],
                |r| Ok((r.get(0)?, r.get::<_, f64>(1)?)),
            )
            .optional()?;
        Ok(r.map(|(h, t)| (h, now - t <= max_age)))
    }

    pub fn put_response(&self, key: &str, dataset: &str, r: &Response) -> R<String> {
        let h = self.put_blob(r)?;
        self.exec(
            "insert or replace into response values (?,?,?,?,?)",
            params![key, dataset, r.url, h, r.fetched_at],
        )?;
        Ok(h)
    }

    // ---- observation partitions ----------------------------------------------------------------------------
    /// Write an observation table and record its coverage atomically; returns the partition id.
    ///
    /// covered : [(series, start, end)], closed day intervals this response answers in full.
    pub fn write_partition(
        &self,
        dataset: &str,
        rows: &[Row],
        blob: &str,
        covered: &[(String, String, String)],
        adapter: &str,
        fetched_at: f64,
    ) -> R<i64> {
        let mut rows = rows.to_vec();
        rows.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        let dir = self.root.join("parts").join(dataset);
        fs::create_dir_all(&dir)?;
        let tmp = dir.join(
            format!(
                "{}.{:?}.part",
                std::process::id(),
                std::thread::current().id()
            )
            .replace(['(', ')'], ""),
        );
        self.duck(|c| {
            c.execute_batch("create or replace temp table obs(series varchar, ref_date varchar, value varchar, status varchar)")?;
            {
                let mut a = c.appender("obs")?;
                for (s, d, v, st) in &rows {
                    a.append_row(duckdb::params![s, d, v, st])?;
                }
            }
            c.execute_batch(&format!("copy obs to {} (format parquet, compression zstd)", lit(&tmp.to_string_lossy())))?;
            Ok(())
        })?;
        let raw = fs::read(&tmp)?;
        let h = sha256(&raw);
        let path = dir.join(format!("{h}.parquet"));
        if path.exists() {
            fs::remove_file(&tmp)?;
        } else {
            fs::rename(&tmp, &path)?;
        }
        if self
            .fail_before_commit
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Err(Error::Io(
                "simulated interruption before manifest commit".into(),
            ));
        }
        let previous = if covered.is_empty() {
            vec![]
        } else {
            let series: Vec<String> = covered
                .iter()
                .map(|c| c.0.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let a = covered.iter().map(|c| c.1.as_str()).min().unwrap();
            let b = covered.iter().map(|c| c.2.as_str()).max().unwrap();
            self.read(dataset, &series, a, b, None)?
        };
        let rel = format!("parts/{dataset}/{h}.parquet");
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("insert into partition(dataset,path,sha256,rows,blob,adapter,created_at) values (?,?,?,?,?,?,?)",
                   params![dataset, rel, h, rows.len() as i64, blob, adapter, fetched_at])?;
        let pid = tx.last_insert_rowid();
        for (s, a, b) in covered {
            tx.execute(
                "insert into coverage values (?,?,?,?,?,?)",
                params![dataset, s, a, b, pid, fetched_at],
            )?;
        }
        let old: HashMap<(&str, &str), &Obs> = previous
            .iter()
            .map(|o| ((o.series.as_str(), o.ref_date.as_str()), o))
            .collect();
        for (s, d, v, _) in &rows {
            if let Some(o) = old.get(&(s.as_str(), d.as_str())).filter(|o| &o.value != v) {
                tx.execute(
                    "insert into revision values (?,?,?,?,?,?,?,?)",
                    params![dataset, s, d, o.value, v, o.partition, pid, fetched_at],
                )?;
            }
        }
        tx.commit()?;
        Ok(pid)
    }

    /// Closed day intervals for one series fetched at or after `min_fetched`.
    pub fn coverage(
        &self,
        dataset: &str,
        series: &str,
        min_fetched: f64,
    ) -> R<Vec<(NaiveDate, NaiveDate)>> {
        let rows = self.q(
            r#"select start, "end" from coverage where dataset=? and series=? and fetched_at>=?"#,
            params![dataset, series, min_fetched],
        )?;
        rows.iter()
            .map(|r| {
                Ok((
                    date(r[0].as_str().unwrap_or(""))?,
                    date(r[1].as_str().unwrap_or(""))?,
                ))
            })
            .collect()
    }

    /// Latest value per (series, ref_date) within [start, end], from the given or all partitions, sorted by key.
    pub fn read(
        &self,
        dataset: &str,
        series: &[String],
        start: &str,
        end: &str,
        partitions: Option<&[i64]>,
    ) -> R<Vec<Obs>> {
        let marks = |n: usize| vec!["?"; n].join(",");
        let parts: Vec<(i64, String)> = {
            let db = self.db.lock().unwrap();
            let (sql, args): (String, Vec<Value>) = match partitions {
                None => (
                    format!(
                        "select distinct p.id, p.path from partition p join coverage c on c.partition=p.id \
                                  where p.dataset=? and c.series in ({})",
                        marks(series.len())
                    ),
                    std::iter::once(json!(dataset))
                        .chain(series.iter().map(|s| json!(s)))
                        .collect(),
                ),
                Some(ps) => (
                    format!(
                        "select id, path from partition where id in ({})",
                        marks(ps.len())
                    ),
                    ps.iter().map(|p| json!(p)).collect(),
                ),
            };
            let args: Vec<rusqlite::types::Value> = args
                .iter()
                .map(|v| match v {
                    Value::Number(n) => rusqlite::types::Value::Integer(n.as_i64().unwrap_or(0)),
                    v => rusqlite::types::Value::Text(v.as_str().unwrap_or("").into()),
                })
                .collect();
            let mut st = db.prepare(&sql)?;
            let rows = st.query_map(params_from_iter(args), |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut parts = parts;
        parts.sort();
        let want: BTreeSet<&str> = series.iter().map(String::as_str).collect();
        let mut best: BTreeMap<(String, String), Obs> = BTreeMap::new();
        for (pid, path) in parts {
            for (s, d, v, st) in self.read_file(&self.root.join(&path))? {
                let day = d.get(..10).unwrap_or(&d);
                if want.contains(s.as_str()) && start <= day && day <= end {
                    best.insert(
                        (s.clone(), d.clone()),
                        Obs {
                            series: s,
                            ref_date: d,
                            value: v,
                            status: st,
                            partition: pid,
                        },
                    );
                }
            }
        }
        Ok(best.into_values().collect())
    }

    fn read_file(&self, p: &Path) -> R<Vec<Row>> {
        self.duck(|c| {
            let mut st = c.prepare(&format!(
                "select series, ref_date, value, status from read_parquet({})",
                lit(&p.to_string_lossy().replace('\\', "/"))
            ))?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub fn verify_partition(&self, pid: i64) -> R<String> {
        let r = self.q(
            "select path, sha256 from partition where id=?",
            params![pid],
        )?;
        let Some(r) = r.first() else {
            return Err(Error::Integrity(format!(
                "partition {pid} is not in the manifest"
            )));
        };
        let (path, h) = (r[0].as_str().unwrap_or(""), r[1].as_str().unwrap_or(""));
        match fs::read(self.root.join(path)) {
            Ok(b) if sha256(&b) == h => Ok(h.into()),
            _ => Err(Error::Integrity(format!(
                "partition {pid} file is missing or altered"
            ))),
        }
    }

    // ---- pins, leases, runs --------------------------------------------------------------------------------
    pub fn pin(&self, name: &str, request: &Value, partitions: &[i64], now: f64) -> R<()> {
        let hashes = partitions
            .iter()
            .map(|&p| self.verify_partition(p))
            .collect::<R<Vec<_>>>()?;
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("delete from pin_partition where name=?", [name])?;
        tx.execute(
            "insert or replace into pin values (?,?,?)",
            params![name, py::dumps(request, false, true, None), now],
        )?;
        for (p, h) in partitions.iter().zip(hashes) {
            tx.execute(
                "insert into pin_partition values (?,?,?)",
                params![name, p, h],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn pinned(&self, name: &str) -> R<(Value, Vec<i64>)> {
        let r = self.q("select request from pin where name=?", params![name])?;
        let Some(r) = r.first() else {
            return Err(Error::Invalid(format!("no pin named '{name}'")));
        };
        let req = serde_json::from_str(r[0].as_str().unwrap_or("null"))?;
        let parts = self.q(
            "select partition from pin_partition where name=?",
            params![name],
        )?;
        Ok((req, parts.iter().filter_map(|r| r[0].as_i64()).collect()))
    }

    /// Cross-process lease; returns whether it is held. An expired lease is taken over.
    pub fn acquire(&self, key: &str, owner: &str, ttl: f64, wait: f64) -> R<bool> {
        let t0 = crate::transport::now();
        loop {
            let now = crate::transport::now();
            let got = {
                let mut db = self.db.lock().unwrap();
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                tx.execute(
                    "delete from lease where key=? and expires<?",
                    params![key, now],
                )?;
                tx.execute(
                    "insert or ignore into lease values (?,?,?)",
                    params![key, owner, now + ttl],
                )?;
                let o: String =
                    tx.query_row("select owner from lease where key=?", [key], |r| r.get(0))?;
                tx.commit()?;
                o == owner
            };
            if got || now - t0 > wait {
                return Ok(got);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    pub fn release(&self, key: &str, owner: &str) -> R<()> {
        self.exec(
            "delete from lease where key=? and owner=?",
            params![key, owner],
        )?;
        Ok(())
    }

    /// One run record, stamped with the wall clock.
    pub fn log(
        &self,
        request: &Value,
        decision: &str,
        requests: u64,
        bytes: u64,
        status: &str,
        detail: &str,
    ) -> R<()> {
        let now = crate::transport::now();
        self.exec("insert into run(at,request,decision,requests,bytes,status,detail) values (?,?,?,?,?,?,?)",
                  params![now, py::dumps(request, false, true, None), decision, requests as i64, bytes as i64, status, detail])?;
        Ok(())
    }

    /// Delete partition and blob files the manifest no longer references. Returns bytes freed.
    pub fn gc(&self) -> R<u64> {
        let keep: BTreeSet<PathBuf> = self
            .q(
                "select path from partition union select path from user_table",
                [],
            )?
            .iter()
            .map(|r| self.root.join(r[0].as_str().unwrap_or("")))
            .chain(
                self.q("select sha256 from blob", [])?
                    .iter()
                    .map(|r| self.blob_path(r[0].as_str().unwrap_or("00"))),
            )
            .map(|p| normal(&p))
            .collect();
        let mut freed = 0;
        for dir in ["parts", "blobs"] {
            for p in files(&self.root.join(dir))? {
                if !keep.contains(&normal(&p)) {
                    freed += fs::metadata(&p)?.len();
                    fs::remove_file(&p)?;
                }
            }
        }
        Ok(freed)
    }
}

/// Path with `/` separators, for comparing manifest paths with directory listings.
fn normal(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().replace('\\', "/"))
}

fn files(d: &Path) -> R<Vec<PathBuf>> {
    let mut out = vec![];
    if d.is_dir() {
        for e in fs::read_dir(d)? {
            let p = e?.path();
            if p.is_dir() {
                out.extend(files(&p)?)
            } else {
                out.push(p)
            }
        }
    }
    Ok(out)
}

pub fn date(s: &str) -> R<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .map_err(|e| Error::Invalid(format!("Invalid isoformat string: '{s}' ({e})")))
}

/// Write through a temporary file in the same directory, so a reader never sees a partial file.
pub fn atomic_write(path: &Path, data: &[u8]) -> R<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(
        format!(
            "{}.{:?}.part",
            std::process::id(),
            std::thread::current().id()
        )
        .replace(['(', ')'], ""),
    );
    let mut f = fs::File::create(&tmp)?;
    std::io::Write::write_all(&mut f, data)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)?;
    Ok(())
}

/// [start, end] minus the union of the closed day intervals in `have`, as sorted closed intervals.
pub fn uncovered(
    start: NaiveDate,
    end: NaiveDate,
    have: &[(NaiveDate, NaiveDate)],
) -> Vec<(NaiveDate, NaiveDate)> {
    let mut have = have.to_vec();
    have.sort();
    let (mut out, mut cur) = (vec![], start);
    for (a, b) in have {
        if b < cur {
            continue;
        }
        if a > end {
            break;
        }
        if a > cur {
            out.push((cur, a - Days::new(1)));
        }
        cur = cur.max(b + Days::new(1));
    }
    if cur <= end {
        out.push((cur, end));
    }
    out
}
