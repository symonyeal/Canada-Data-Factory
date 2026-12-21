//! A recorded-fixture server behind the transport's `Client` trait, and sessions over a scratch store.
#![allow(dead_code)]
use canada_data::{
    session::Session,
    transport::{Client, Reply, Transport},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

pub fn fix(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// A fresh empty directory for one test under Cargo's integration-test scratch folder.
pub fn tmp(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "canada-{name}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub fn reply(status: u16, body: &[u8], headers: &[(&str, &str)]) -> Reply {
    let h = |k: &str| headers.iter().find(|x| x.0 == k).map(|x| x.1.to_string());
    Reply {
        status,
        location: h("location").unwrap_or_default(),
        retry_after: h("retry-after"),
        content_type: h("content-type").unwrap_or_default(),
        body: Box::new(std::io::Cursor::new(body.to_vec())),
    }
}

pub fn ok_json(v: &Value) -> Reply {
    reply(
        200,
        &serde_json::to_vec(v).unwrap(),
        &[("content-type", "application/json")],
    )
}

type Route = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// Serves recorded fixtures and a synthetic Valet; records every URL requested.
#[derive(Default)]
pub struct Fake {
    pub calls: Mutex<Vec<String>>,
    pub valet: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
    pub routes: Mutex<Vec<(String, Route)>>,
    pub delay: Mutex<f64>,
}

impl Fake {
    pub fn new() -> Arc<Self> {
        let f = Fake::default();
        {
            let mut v = f.valet.lock().unwrap();
            for (s, d, x) in [
                ("FXUSDCAD", "2024-01-03", "1.3356"),
                ("FXUSDCAD", "2024-01-04", "1.3354"),
                ("FXEURCAD", "2024-01-03", "1.4577"),
                ("FXEURCAD", "2024-01-04", "1.4623"),
            ] {
                v.entry(s.into()).or_default().insert(d.into(), x.into());
            }
            for d in 5..32 {
                let day = chrono::NaiveDate::from_ymd_opt(2024, 1, d).unwrap();
                if chrono::Datelike::weekday(&day).num_days_from_monday() < 5 {
                    v.get_mut("FXUSDCAD")
                        .unwrap()
                        .insert(day.to_string(), format!("1.34{d:02}"));
                    v.get_mut("FXEURCAD")
                        .unwrap()
                        .insert(day.to_string(), format!("1.46{d:02}"));
                }
            }
        }
        Arc::new(f)
    }

    pub fn route(&self, prefix: &str, f: impl Fn(&str) -> Reply + Send + Sync + 'static) {
        self.routes
            .lock()
            .unwrap()
            .push((prefix.into(), Arc::new(f)));
    }

    pub fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    pub fn call(&self, i: usize) -> String {
        self.calls.lock().unwrap()[i].clone()
    }

    fn handle(&self, url: &str) -> Reply {
        self.calls.lock().unwrap().push(url.into());
        let delay = *self.delay.lock().unwrap();
        if delay > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(delay));
        }
        let route = self
            .routes
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _)| url.starts_with(p.as_str()))
            .map(|r| r.1.clone());
        if let Some(f) = route {
            return f(url);
        }
        let u = reqwest::Url::parse(url).unwrap();
        let q = |k: &str| {
            u.query_pairs()
                .find(|p| p.0 == k)
                .map(|p| p.1.to_string())
                .unwrap_or_default()
        };
        let path = u.path();
        if let Some(rest) = path.strip_prefix("/valet/observations/") {
            let series: Vec<&str> = rest.split('/').next().unwrap().split(',').collect();
            let (a, b) = (q("start_date"), q("end_date"));
            let v = self.valet.lock().unwrap();
            let none = BTreeMap::new();
            let get = |s: &str| v.get(s).unwrap_or(&none);
            let days: std::collections::BTreeSet<&String> = series
                .iter()
                .flat_map(|s| get(s).keys())
                .filter(|d| a.as_str() <= d.as_str() && d.as_str() <= b.as_str())
                .collect();
            let obs: Vec<Value> = days
                .iter()
                .map(|d| {
                    let mut o = serde_json::Map::new();
                    o.insert("d".into(), json!(d));
                    for s in &series {
                        if let Some(x) = get(s).get(*d) {
                            o.insert(s.to_string(), json!({"v": x}));
                        }
                    }
                    Value::Object(o)
                })
                .collect();
            let detail: serde_json::Map<String, Value> = series
                .iter()
                .map(|s| {
                    (
                        s.to_string(),
                        json!({"label": s, "metadata": {"unit": "CAD"}}),
                    )
                })
                .collect();
            return ok_json(&json!({"seriesDetail": detail, "observations": obs}));
        }
        if path == "/en/node/81816" {
            return reply(
                302,
                b"",
                &[("location", "/en/alert-recall/auro-canagliflozin")],
            );
        }
        if path == "/en/alert-recall/auro-canagliflozin" {
            return reply(
                200,
                &std::fs::read(fix("recall_81816.html")).unwrap(),
                &[("content-type", "text/html")],
            );
        }
        if path == "/api/drug/drugproduct/" {
            let body = if url.contains("din=02510375") {
                std::fs::read(fix("dpd_drugproduct_02510375.json")).unwrap()
            } else {
                b"[]".to_vec()
            };
            return reply(200, &body, &[]);
        }
        reply(404, b"", &[])
    }
}

pub struct FakeClient(pub Arc<Fake>);

impl Client for FakeClient {
    fn send(&self, _method: &str, url: &str, _payload: Option<&Value>) -> Result<Reply, String> {
        Ok(self.0.handle(url))
    }
}

type Answer = dyn Fn(&str) -> Result<Reply, String> + Send + Sync;

/// A client answering every request with its function.
pub struct Handler(pub Box<Answer>);

impl Client for Handler {
    fn send(&self, _method: &str, url: &str, _payload: Option<&Value>) -> Result<Reply, String> {
        (self.0)(url)
    }
}

pub fn transport(c: impl Client + 'static, budget: u64) -> Transport {
    let mut t = Transport::with(Box::new(c), budget);
    t.sleep = Box::new(|_| {});
    t
}

pub fn session(fake: &Arc<Fake>, root: &std::path::Path, policy: &str) -> Session {
    Session::new(
        root,
        policy,
        Some(transport(FakeClient(fake.clone()), 100 << 20)),
    )
    .unwrap()
}
