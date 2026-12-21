//! Session: validate -> plan -> local coverage check -> remote tasks -> commit partitions -> result with evidence.
//!
//! Policies:
//!     prefer_fresh  fetch what is missing or older than the dataset's max_age (default)
//!     allow_stale   use any stored coverage; fetch only what was never stored
//!     offline       never use the network; a missing interval fails with Incomplete and zero requests
use crate::{
    Error, R, graph, health, protocols, py, registry,
    series::{self, Row},
    store::{Obs, Store, date, lit, uncovered},
    transport::{self, Response, Transport},
};
use regex::Regex;
use rusqlite::params;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, atomic::Ordering::Relaxed},
};

pub const POLICIES: [&str; 3] = ["prefer_fresh", "allow_stale", "offline"];
const REQUEST_VERSION: i64 = 1;

/// Several series of one dataset over a closed date interval.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub dataset: String,
    pub series: Vec<String>,
    pub start: String,
    pub end: String,
}

impl Series {
    pub fn new(dataset: &str, series: &[&str], start: &str, end: &str) -> Self {
        Series {
            dataset: dataset.into(),
            series: series.iter().map(|s| s.to_string()).collect(),
            start: start.into(),
            end: end.into(),
        }
    }

    pub fn json(&self) -> Value {
        json!({"v": REQUEST_VERSION, "kind": "series", "dataset": self.dataset, "series": self.series,
               "start": self.start, "end": self.end})
    }

    pub fn from_json(d: &Value) -> R<Self> {
        if d["v"].as_i64() != Some(REQUEST_VERSION) || d["kind"] != "series" {
            return Err(Error::Invalid(format!("unsupported request {d}")));
        }
        let s = |k: &str| d[k].as_str().unwrap_or("").to_string();
        let series = d["series"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(String::from))
            .collect();
        Ok(Series {
            dataset: s("dataset"),
            series,
            start: s("start"),
            end: s("end"),
        })
    }
}

/// Bank of Canada Valet series, e.g. `fx(&["FXUSDCAD", "FXEURCAD"], "2024-01-03", "2024-01-04")`.
pub fn fx(series: &[&str], start: &str, end: &str) -> Series {
    Series::new("boc.valet", series, start, end)
}

/// Statistics Canada vectors by reference period, e.g. `vectors(&["1", "2"], "2025-01-01", "2025-12-31")`.
pub fn vectors(ids: &[&str], start: &str, end: &str) -> Series {
    Series::new("statcan.vector", ids, start, end)
}

/// One remote request of a plan.
#[derive(Debug, Clone)]
pub struct Task {
    pub dataset: String,
    pub series: Vec<String>,
    pub start: String,
    pub end: String,
    pub url: String,
}

/// The rows a request answers, the partitions they came from and how they were obtained.
pub struct Fetched {
    pub request: Series,
    pub obs: Vec<Obs>,
    pub partitions: Vec<i64>,
    pub requests: u64,
    pub decision: String,
    pub warnings: Vec<String>,
}

pub const COLUMNS: [&str; 4] = ["series", "ref_date", "value", "status"];

impl Fetched {
    pub fn rows(&self) -> Vec<Row> {
        self.obs
            .iter()
            .map(|o| {
                (
                    o.series.clone(),
                    o.ref_date.clone(),
                    o.value.clone(),
                    o.status.clone(),
                )
            })
            .collect()
    }

    /// Rows as objects keyed by column.
    pub fn records(&self) -> Vec<Value> {
        self.obs.iter().map(|o| json!({"series": o.series, "ref_date": o.ref_date, "value": o.value, "status": o.status})).collect()
    }

    /// Partition -> raw blob -> URL and retrieval time for every row in the result.
    pub fn evidence(&self, s: &Store) -> R<Vec<Value>> {
        if self.partitions.is_empty() {
            return Ok(vec![]);
        }
        let sql = format!(
            "select p.id, p.sha256, p.blob, b.url, b.fetched_at from partition p left join blob b on \
                           b.sha256=p.blob where p.id in ({}) order by p.id",
            vec!["?"; self.partitions.len()].join(",")
        );
        let args: Vec<&dyn rusqlite::ToSql> = self
            .partitions
            .iter()
            .map(|p| p as &dyn rusqlite::ToSql)
            .collect();
        Ok(s.q(&sql, args.as_slice())?.into_iter().map(|r| {
            json!({"partition": r[0], "sha256": r[1], "blob": r[2], "url": r[3], "fetched_at": r[4]})
        }).collect())
    }

    /// CSV with every value quoted, plus a companion `<stem>.manifest.json` naming the request, partitions and
    /// sources.
    pub fn to_csv(&self, s: &Store, path: &Path) -> R<()> {
        let q = |x: &str| format!("\"{}\"", x.replace('"', "\"\""));
        let mut out = COLUMNS.iter().map(|c| q(c)).collect::<Vec<_>>().join(",") + "\n";
        for (a, b, c, d) in self.rows() {
            let f = [Some(a), Some(b), c, d].map(|x| x.map_or(String::new(), |x| q(&x)));
            out += &(f.join(",") + "\n");
        }
        fs::write(path, out)?;
        let d = registry::get(&self.request.dataset)?;
        let m = json!({"request": self.request.json(), "rows": self.obs.len(), "evidence": self.evidence(s)?,
                       "publisher": d.publisher, "licence": d.licence, "terms": d.terms});
        fs::write(
            path.with_extension("manifest.json"),
            py::dumps(&m, false, true, Some(1)),
        )?;
        Ok(())
    }
}

/// Assertions reached from a start entity.
pub struct Trace {
    pub start: String,
    pub assertions: Vec<Value>,
    pub truncated: bool,
    /// Hub entities not expanded.
    pub blocked: Vec<String>,
}

impl Trace {
    pub fn entities(&self, prefix: &str) -> Vec<String> {
        let all: BTreeSet<String> = self
            .assertions
            .iter()
            .flat_map(|a| a["participants"].as_array().cloned().unwrap_or_default())
            .filter_map(|p| p["entity"].as_str().map(String::from))
            .filter(|e| e.starts_with(prefix))
            .collect();
        all.into_iter().collect()
    }

    pub fn evidence(&self) -> String {
        let mut lines = vec![];
        for a in &self.assertions {
            let who: Vec<String> = a["participants"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    format!(
                        "{}={}",
                        p["role"].as_str().unwrap_or(""),
                        p["entity"].as_str().unwrap_or("")
                    )
                })
                .collect();
            for e in a["evidence"].as_array().into_iter().flatten() {
                let blob = e["blob"].as_str().unwrap_or("");
                lines.push(format!(
                    "{}: {} <- {} [{}] sha256:{}",
                    a["type"].as_str().unwrap_or(""),
                    who.join(", "),
                    e["url"].as_str().unwrap_or(""),
                    e["locator"].as_str().unwrap_or(""),
                    &blob[..blob.len().min(12)]
                ));
            }
        }
        lines.join("\n")
    }
}

pub struct Session {
    pub store: Store,
    pub policy: String,
    http: OnceLock<Transport>,
    owner: String,
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Seconds since the epoch; tests move it.
    pub clock: Box<dyn Fn() -> f64 + Send + Sync>,
}

impl Session {
    pub fn new(root: &Path, policy: &str, transport: Option<Transport>) -> R<Self> {
        if !POLICIES.contains(&policy) {
            return Err(Error::Invalid(format!(
                "policy must be one of {POLICIES:?}"
            )));
        }
        let http = OnceLock::new();
        if let Some(t) = transport {
            let _ = http.set(t);
        }
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let owner = format!(
            "{}-{:08x}",
            std::process::id(),
            N.fetch_add(1, Relaxed) ^ transport::now().to_bits()
        );
        Ok(Session {
            store: Store::open(root)?,
            policy: policy.into(),
            http,
            owner,
            locks: Mutex::default(),
            clock: Box::new(transport::now),
        })
    }

    /// Store `<base>/<name>`, base being `root`, else `CANADA_DATA_HOME`, else `~/.canada-data`.
    pub fn open(name: &str, policy: &str, root: Option<&Path>) -> R<Self> {
        let base = match root {
            Some(r) => r.to_path_buf(),
            None => std::env::var_os("CANADA_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(
                        std::env::var_os("USERPROFILE")
                            .or_else(|| std::env::var_os("HOME"))
                            .unwrap_or_default(),
                    )
                    .join(".canada-data")
                }),
        };
        Self::new(&base.join(name), policy, None)
    }

    /// Created on first network use, so offline work never builds an HTTP client.
    pub fn http(&self) -> R<&Transport> {
        if let Some(t) = self.http.get() {
            return Ok(t);
        }
        let t = Transport::new()?;
        Ok(self.http.get_or_init(|| t))
    }

    fn now(&self) -> f64 {
        (self.clock)()
    }

    // ---- validation and planning -------------------------------------------------------------------------
    fn normalize(&self, r: &Series) -> R<(Series, &'static registry::Dataset)> {
        let d = registry::get(&r.dataset)?;
        let a = series::adapter(&r.dataset)
            .ok_or_else(|| Error::Invalid(format!("{} is not a series dataset", r.dataset)))?;
        let (s, e) = (date(&r.start)?, date(&r.end)?);
        let mut ser: Vec<String> = vec![];
        for x in &r.series {
            let n = (a.norm)(x)?;
            if !ser.contains(&n) {
                ser.push(n);
            }
        }
        if ser.is_empty() || s > e {
            return Err(Error::Invalid(
                "need at least one series and start <= end".into(),
            ));
        }
        if d.billing != "free" || d.reviewed.is_empty() {
            return Err(Error::Unavailable(format!(
                "{} has no reviewed free access route",
                d.id
            )));
        }
        Ok((
            Series {
                dataset: r.dataset.clone(),
                series: ser,
                start: s.to_string(),
                end: e.to_string(),
            },
            d,
        ))
    }

    /// Remote tasks for a batch: identical (dataset, interval) gaps across requests are merged and chunked.
    pub fn plan(&self, requests: &[Series], policy: &str) -> R<(Vec<Series>, Vec<Task>)> {
        let mut groups: BTreeMap<(String, String, String), BTreeSet<String>> = BTreeMap::new();
        let mut normalized = vec![];
        for r in requests {
            let (r, d) = self.normalize(r)?;
            let min_fetched = if policy == "prefer_fresh" {
                self.now() - d.max_age
            } else {
                0.0
            };
            let (a, b) = (date(&r.start)?, date(&r.end)?);
            for s in &r.series {
                for (x, y) in uncovered(a, b, &self.store.coverage(&r.dataset, s, min_fetched)?) {
                    groups
                        .entry((r.dataset.clone(), x.to_string(), y.to_string()))
                        .or_default()
                        .insert(s.clone());
                }
            }
            normalized.push(r);
        }
        let mut tasks = vec![];
        for ((ds, a, b), ser) in groups {
            let ad = series::adapter(&ds).unwrap();
            let ser: Vec<String> = ser.into_iter().collect();
            for chunk in ser.chunks(ad.cap) {
                tasks.push(Task {
                    dataset: ds.clone(),
                    series: chunk.to_vec(),
                    start: a.clone(),
                    end: b.clone(),
                    url: (ad.url)(chunk, &a, &b),
                });
            }
        }
        Ok((normalized, tasks))
    }

    /// Offline plan: what is local, what would be requested, and the terms that apply. No network I/O.
    pub fn explain(&self, requests: &[Series]) -> R<Value> {
        let (normalized, tasks) = self.plan(requests, &self.policy)?;
        let offline = self.policy == "offline";
        let terms: Map<String, Value> = normalized
            .iter()
            .map(|r| Ok((r.dataset.clone(), json!(registry::get(&r.dataset)?.terms))))
            .collect::<R<_>>()?;
        Ok(
            json!({"policy": self.policy, "requests": normalized.iter().map(Series::json).collect::<Vec<_>>(),
                  "remote": tasks.iter().map(|t| json!({"dataset": t.dataset, "series": t.series, "start": t.start,
                                                        "end": t.end, "url": t.url})).collect::<Vec<_>>(),
                  "estimated_requests": if offline { 0 } else { tasks.len() },
                  "offline_missing": if offline { tasks.iter().map(|t| json!(t.series)).collect() } else { vec![] },
                  "terms": terms}),
        )
    }

    // ---- fetch -------------------------------------------------------------------------------------------
    fn lock(&self, key: &str) -> Arc<Mutex<()>> {
        self.locks
            .lock()
            .unwrap()
            .entry(key.into())
            .or_default()
            .clone()
    }

    /// One result per request, under the session policy or `policy`.
    pub fn fetch(&self, requests: &[Series], policy: Option<&str>) -> R<Vec<Fetched>> {
        let policy = policy.unwrap_or(&self.policy).to_string();
        let datasets: BTreeSet<&str> = requests.iter().map(|r| r.dataset.as_str()).collect();
        let locks: Vec<_> = datasets.iter().map(|d| self.lock(d)).collect();
        let _guards: Vec<_> = locks.iter().map(|l| l.lock().unwrap()).collect();
        let mut held = vec![];
        let out = (|| {
            for d in &datasets {
                if policy != "offline"
                    && self
                        .store
                        .acquire(&format!("fetch:{d}"), &self.owner, 120.0, 130.0)?
                {
                    held.push(*d);
                }
            }
            let (normalized, tasks) = self.plan(requests, &policy)?;
            if !tasks.is_empty() && policy == "offline" {
                let missing = json!(
                    tasks
                        .iter()
                        .map(|t| json!([t.series, t.start, t.end]))
                        .collect::<Vec<_>>()
                );
                let reqs = json!(normalized.iter().map(Series::json).collect::<Vec<_>>());
                self.store.log(
                    &reqs,
                    "offline-miss",
                    0,
                    0,
                    "incomplete",
                    &py::dumps(&missing, false, true, None),
                )?;
                return Err(Error::Incomplete(
                    format!("offline: {} interval(s) not stored", tasks.len()),
                    missing,
                ));
            }
            let (mut sent, mut bytes) = (0, 0);
            if !tasks.is_empty() {
                let h = self.http()?;
                let (n0, b0) = (h.requests.load(Relaxed), h.bytes.load(Relaxed));
                self.run_tasks(&tasks)?;
                (sent, bytes) = (h.requests.load(Relaxed) - n0, h.bytes.load(Relaxed) - b0);
            }
            let decision = if tasks.is_empty() {
                "local".to_string()
            } else {
                format!("fetched {} task(s)", tasks.len())
            };
            for r in &normalized {
                self.store
                    .log(&r.json(), &decision, sent, bytes, "complete", "")?;
            }
            Ok((normalized, sent, decision))
        })();
        for d in held {
            self.store.release(&format!("fetch:{d}"), &self.owner)?;
        }
        let (normalized, sent, decision) = out?;
        normalized
            .into_iter()
            .map(|r| {
                let obs = self
                    .store
                    .read(&r.dataset, &r.series, &r.start, &r.end, None)?;
                let partitions: Vec<i64> = obs
                    .iter()
                    .map(|o| o.partition)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let got: BTreeSet<&str> = obs.iter().map(|o| o.series.as_str()).collect();
                let warnings = r
                    .series
                    .iter()
                    .filter(|s| !got.contains(s.as_str()))
                    .map(|s| format!("{s}: no observations published in {}..{}", r.start, r.end))
                    .collect();
                Ok(Fetched {
                    request: r,
                    obs,
                    partitions,
                    requests: sent,
                    decision: decision.clone(),
                    warnings,
                })
            })
            .collect()
    }

    /// Run tasks on up to eight threads; the first failure in task order is returned.
    fn run_tasks(&self, tasks: &[Task]) -> R<()> {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: Mutex<Vec<Option<R<()>>>> =
            Mutex::new((0..tasks.len()).map(|_| None).collect());
        std::thread::scope(|sc| {
            for _ in 0..tasks.len().min(8) {
                sc.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Relaxed);
                        let Some(t) = tasks.get(i) else { break };
                        let r = self.run_task(t);
                        results.lock().unwrap()[i] = Some(r);
                    }
                });
            }
        });
        results
            .into_inner()
            .unwrap()
            .into_iter()
            .flatten()
            .collect()
    }

    fn run_task(&self, t: &Task) -> R<()> {
        let ad = series::adapter(&t.dataset).unwrap();
        let resp = self.http()?.get(&t.url)?;
        let (rows, _meta) = (ad.parse)(&resp.body, &t.series, &t.start, &t.end)?;
        let blob = self.store.put_blob(&resp)?;
        let covered: Vec<_> = t
            .series
            .iter()
            .map(|s| (s.clone(), t.start.clone(), t.end.clone()))
            .collect();
        self.store.write_partition(
            &t.dataset,
            &rows,
            &blob,
            &covered,
            &format!("{}@1", t.dataset),
            resp.fetched_at,
        )?;
        Ok(())
    }

    // ---- pins, replay and revisions ------------------------------------------------------------------------
    pub fn pin(&self, name: &str, r: &Fetched) -> R<()> {
        self.store
            .pin(name, &r.request.json(), &r.partitions, self.now())
    }

    /// The pinned result exactly, from verified local partitions, with zero network requests.
    pub fn replay(&self, name: &str) -> R<Fetched> {
        let (req, parts) = self.store.pinned(name)?;
        let r = Series::from_json(&req)?;
        for &p in &parts {
            self.store.verify_partition(p)?;
        }
        let obs = self
            .store
            .read(&r.dataset, &r.series, &r.start, &r.end, Some(&parts))?;
        Ok(Fetched {
            request: r,
            obs,
            partitions: parts,
            requests: 0,
            decision: "replay".into(),
            warnings: vec![],
        })
    }

    /// Rows added, removed or changed between a pin and the latest stored or fetched values (or another pin).
    pub fn diff(&self, name: &str, against: &str) -> R<Value> {
        let old = self.replay(name)?;
        let new = if against == "latest" {
            self.fetch(std::slice::from_ref(&old.request), None)?
                .remove(0)
        } else {
            self.replay(against)?
        };
        let key = |f: &Fetched| {
            f.obs
                .iter()
                .map(|o| ((o.series.clone(), o.ref_date.clone()), o.value.clone()))
                .collect::<BTreeMap<_, _>>()
        };
        let (a, b) = (key(&old), key(&new));
        let k = |x: &(String, String)| json!([x.0, x.1]);
        Ok(
            json!({"added": b.keys().filter(|x| !a.contains_key(*x)).map(k).collect::<Vec<_>>(),
                  "removed": a.keys().filter(|x| !b.contains_key(*x)).map(k).collect::<Vec<_>>(),
                  "changed": a.iter().filter(|(x, v)| b.get(*x).is_some_and(|w| w != *v))
                      .map(|(x, v)| json!([k(x), v, b[x]])).collect::<Vec<_>>()}),
        )
    }

    pub fn revisions(&self, dataset: Option<&str>) -> R<Vec<Vec<Value>>> {
        self.store.q(
            "select dataset, series, ref_date, old, new, old_partition, new_partition, detected_at \
                      from revision where ? is null or dataset=? order by detected_at",
            params![dataset, dataset],
        )
    }

    // ---- small lookups (cached JSON or HTML) ----------------------------------------------------------------
    /// Cached body of one URL (POST when `payload` is given); the raw response is stored.
    pub fn call_raw(&self, dataset: &str, url: &str, payload: Option<&Value>) -> R<Vec<u8>> {
        let d = registry::get(dataset)?;
        let key = py::key(&json!([dataset, url, payload]));
        match self.store.response(&key, d.max_age, self.now())? {
            Some((h, fresh)) if fresh || self.policy != "prefer_fresh" => self.store.blob(&h),
            _ if self.policy == "offline" => Err(Error::Incomplete(
                format!("offline: {url} not stored"),
                json!([url]),
            )),
            _ => {
                let h = self.http()?;
                let r = match payload {
                    Some(p) => h.post(url, p)?,
                    None => h.get(url)?,
                };
                self.store.put_response(&key, dataset, &r)?;
                Ok(r.body.clone())
            }
        }
    }

    pub fn call(&self, dataset: &str, url: &str, payload: Option<&Value>) -> R<Value> {
        Ok(serde_json::from_slice(
            &self.call_raw(dataset, url, payload)?,
        )?)
    }

    /// All items of a paginated reader, each page cached; returns (items, complete).
    pub fn pages(
        &self,
        dataset: &str,
        url: &str,
        parse: protocols::Parse,
        cap: usize,
    ) -> R<(Vec<Value>, bool)> {
        protocols::paginate(&mut |u| self.call(dataset, u, None), url, parse, cap)
    }

    // ---- evidence graph -----------------------------------------------------------------------------------
    /// Fetch a notice page and record one scope assertion per (product, lot). Returns their versions.
    pub fn load_recall(&self, recall: &str) -> R<Vec<String>> {
        let (notice, nid) = health::notice_id(recall)?;
        let url = health::notice_url(nid);
        let html = self.call_raw("hc.recalls", &url, None)?;
        let h = self.store.put_blob(&Response {
            url: url.clone(),
            status: 200,
            body: html.clone(),
            content_type: "text/html".into(),
            fetched_at: self.now(),
            attempts: 1,
        })?;
        let rows = health::affected_products(&String::from_utf8_lossy(&html));
        health::scope_assertions(&notice, &rows)
            .into_iter()
            .map(|(fk, parts, attrs, loc)| {
                let ev = graph::Evidence {
                    blob: &h,
                    url: &url,
                    locator: &loc,
                    retrieved_at: self.now(),
                    method: "html-table",
                };
                graph::assert(&self.store, "scope", &fk, &parts, &attrs, &ev, self.now())
            })
            .collect()
    }

    /// Record the DPD registration for a DIN (leading zeros kept). Returns versions, none when not found.
    pub fn load_product(&self, din: &str) -> R<Vec<String>> {
        let din = din.rsplit(':').next().unwrap_or(din);
        let url = health::dpd_url("drugproduct", &crate::kv(&[("din", din)]))?;
        let body = self.call_raw("hc.dpd", &url, None)?;
        let h = self.store.put_blob(&Response {
            url: url.clone(),
            status: 200,
            body: body.clone(),
            content_type: "application/json".into(),
            fetched_at: self.now(),
            attempts: 1,
        })?;
        let list: Vec<Value> = serde_json::from_slice(&body)?;
        let mut out = vec![];
        for (i, p) in list.iter().enumerate() {
            if p["drug_identification_number"].as_str() != Some(din) {
                continue;
            }
            let code = py::str(&p["drug_code"]);
            let attrs: Map<String, Value> = [
                "brand_name",
                "company_name",
                "class_name",
                "last_update_date",
            ]
            .iter()
            .map(|k| (k.to_string(), p[*k].clone()))
            .collect();
            let parts = vec![
                ("product".to_string(), format!("din:{din}")),
                ("drug_code".to_string(), format!("dpd:{code}")),
            ];
            let loc = format!("$[{i}]");
            let ev = graph::Evidence {
                blob: &h,
                url: &url,
                locator: &loc,
                retrieved_at: self.now(),
                method: "json",
            };
            out.push(graph::assert(
                &self.store,
                "registered_product",
                &format!("registered_product|din:{din}|dpd:{code}"),
                &parts,
                &attrs,
                &ev,
                self.now(),
            )?);
        }
        Ok(out)
    }

    /// Whole assertions reachable from an entity (`recall:RA-81816`, `din:02510375`); loads missing notice and
    /// registry evidence first unless offline.
    pub fn trace(&self, start: &str, via: &[&str], depth: usize, limit: usize) -> R<Trace> {
        let start = match start.split_once(':') {
            Some((p, id)) if p.eq_ignore_ascii_case("recall") => {
                format!("recall:{}", health::notice_id(id)?.0)
            }
            _ => start.to_string(),
        };
        let mut loaded = BTreeSet::new();
        let mut expand = |e: &str| -> R<()> {
            if self.policy == "offline" || !loaded.insert(e.to_string()) {
                return Ok(());
            }
            if let Some(id) = e.strip_prefix("recall:")
                && via.contains(&"scope")
                && graph::touching(&self.store, e, &["scope"])?.is_empty()
            {
                self.load_recall(id)?;
            }
            if e.starts_with("din:")
                && via.contains(&"registered_product")
                && graph::touching(&self.store, e, &["registered_product"])?.is_empty()
            {
                self.load_product(e)?;
            }
            Ok(())
        };
        let mut blocked = BTreeSet::new();
        let (assertions, truncated) = graph::trace(
            &self.store,
            &start,
            via,
            depth,
            limit,
            &mut expand,
            10_000,
            &mut blocked,
        )?;
        Ok(Trace {
            start,
            assertions,
            truncated,
            blocked: blocked.into_iter().collect(),
        })
    }

    // ---- user tables ---------------------------------------------------------------------------------------
    /// Store a CSV or Parquet file as an immutable table queryable by `name` in [`Session::sql`].
    pub fn import_table(&self, name: &str, file: &Path) -> R<()> {
        static ID: std::sync::LazyLock<Regex> =
            std::sync::LazyLock::new(|| Regex::new(r"^[^\W\d]\w*$").unwrap());
        if !ID.is_match(name) {
            return Err(Error::Invalid("table name must be an identifier".into()));
        }
        let dir = self.store.root.join("parts").join("user");
        fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!("{name}.{}.part", std::process::id()));
        let src = file.to_string_lossy().replace('\\', "/");
        let rows: i64 = self.store.duck(|c| {
            c.execute_batch(&format!(
                "copy (select * from {}) to {} (format parquet, compression zstd)",
                lit(&src),
                lit(&tmp.to_string_lossy())
            ))?;
            Ok(
                c.query_row(&format!("select count(*) from {}", lit(&src)), [], |r| {
                    r.get(0)
                })?,
            )
        })?;
        let raw = fs::read(&tmp)?;
        let h = crate::sha256(&raw);
        fs::rename(&tmp, dir.join(format!("{h}.parquet")))?;
        self.store.exec(
            "insert or replace into user_table values (?,?,?,?,?)",
            params![name, format!("parts/user/{h}.parquet"), h, rows, self.now()],
        )?;
        Ok(())
    }

    pub fn tables(&self) -> R<Vec<Vec<Value>>> {
        self.store.q(
            "select name, rows, sha256 from user_table order by name",
            [],
        )
    }

    pub fn drop_table(&self, name: &str) -> R<()> {
        self.store
            .exec("delete from user_table where name=?", params![name])?;
        Ok(())
    }

    /// A DuckDB connection with read-only views: `observations` (every stored partition, superseded values
    /// included; fetch returns the latest per key) and each user table.
    pub fn sql(&self) -> R<duckdb::Connection> {
        let c = duckdb::Connection::open_in_memory()?;
        let mut parts: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for r in self
            .store
            .q("select dataset, path from partition order by id", [])?
        {
            let p = self
                .store
                .root
                .join(r[1].as_str().unwrap_or(""))
                .to_string_lossy()
                .replace('\\', "/");
            parts
                .entry(r[0].as_str().unwrap_or("").into())
                .or_default()
                .push(lit(&p));
        }
        let selects: Vec<String> = parts
            .iter()
            .map(|(ds, ps)| {
                format!(
                    "select {} as dataset, * from read_parquet([{}])",
                    lit(ds),
                    ps.join(", ")
                )
            })
            .collect();
        let body = if selects.is_empty() {
            "select null::varchar dataset, null::varchar series, null::varchar ref_date, null::varchar \"value\", \
             null::varchar status where false".to_string()
        } else {
            selects.join(" union all by name ")
        };
        c.execute_batch(&format!("create view observations as {body}"))?;
        for r in self.store.q("select name, path from user_table", [])? {
            let p = self
                .store
                .root
                .join(r[1].as_str().unwrap_or(""))
                .to_string_lossy()
                .replace('\\', "/");
            c.execute_batch(&format!(
                "create view {} as select * from read_parquet({})",
                r[0].as_str().unwrap_or(""),
                lit(&p)
            ))?;
        }
        Ok(c)
    }
}

/// Columns and rows of a query, each value as Python's `str` would print it (None as empty).
pub fn query(c: &duckdb::Connection, sql: &str) -> R<(Vec<String>, Vec<Vec<String>>)> {
    use duckdb::types::Value as V;
    let mut st = c.prepare(sql)?;
    let mut rows = st.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let n = r.as_ref().column_count();
        out.push(
            (0..n)
                .map(|i| {
                    Ok(match r.get::<_, V>(i)? {
                        V::Null => String::new(),
                        V::Boolean(b) => (if b { "True" } else { "False" }).into(),
                        V::Float(f) => py::float(f as f64),
                        V::Double(f) => py::float(f),
                        V::Text(t) => t,
                        v => text(v),
                    })
                })
                .collect::<R<Vec<_>>>()?,
        );
    }
    let cols = rows.as_ref().map(|s| s.column_names()).unwrap_or_default();
    Ok((cols, out))
}

/// Integers and other scalars through their SQL text form.
fn text(v: duckdb::types::Value) -> String {
    use duckdb::types::Value as V;
    match v {
        V::TinyInt(x) => x.to_string(),
        V::SmallInt(x) => x.to_string(),
        V::Int(x) => x.to_string(),
        V::BigInt(x) => x.to_string(),
        V::HugeInt(x) => x.to_string(),
        V::UTinyInt(x) => x.to_string(),
        V::USmallInt(x) => x.to_string(),
        V::UInt(x) => x.to_string(),
        V::UBigInt(x) => x.to_string(),
        V::Decimal(x) => x.to_string(),
        V::Date32(d) => chrono::NaiveDate::from_num_days_from_ce_opt(719_163 + d)
            .map_or(d.to_string(), |x| x.to_string()),
        v => format!("{v:?}"),
    }
}
