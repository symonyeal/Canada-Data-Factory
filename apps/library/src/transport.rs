//! HTTP access shared by every adapter.
//!
//! One connection pool per session. Limits: 8 requests in flight, 2 per host, 3 attempts for safe reads with
//! jittered backoff that honours Retry-After, and a byte budget per session. Equal requests in flight are
//! coalesced, so N concurrent callers cause one transfer. Redirects are followed only to registry hosts.
//! Certificates are verified against the operating-system trust store (office proxies on Windows sign with roots
//! that bundled certificate lists lack).
use crate::{Error, R, py, registry, sha256};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    io::Read,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const UA: &str = "CanadaAtlas/0.2 (local research library; public data)";
const RETRY: [u16; 8] = [408, 409, 425, 429, 500, 502, 503, 504];
const REDIRECT: [u16; 5] = [301, 302, 303, 307, 308];

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// One HTTP exchange before policy: status, the headers policy reads, and the unread body.
pub struct Reply {
    pub status: u16,
    pub location: String,
    pub retry_after: Option<String>,
    pub content_type: String,
    pub body: Box<dyn Read + Send>,
}

/// The wire. `Err` is a connection, TLS or timeout failure, which policy retries.
pub trait Client: Send + Sync {
    fn send(&self, method: &str, url: &str, payload: Option<&Value>) -> Result<Reply, String>;
}

struct Wire(reqwest::blocking::Client);

impl Client for Wire {
    fn send(&self, method: &str, url: &str, payload: Option<&Value>) -> Result<Reply, String> {
        let rq = if method == "POST" {
            self.0.post(url)
        } else {
            self.0.get(url)
        };
        let rq = match payload {
            Some(p) => rq
                .header("content-type", "application/json")
                .body(serde_json::to_vec(p).unwrap_or_default()),
            None => rq,
        };
        let r = rq.send().map_err(|e| format!("{e:?}"))?;
        let h = |k: &str| {
            r.headers()
                .get(k)
                .and_then(|v| v.to_str().ok())
                .map(String::from)
        };
        Ok(Reply {
            status: r.status().as_u16(),
            location: h("location").unwrap_or_default(),
            retry_after: h("retry-after"),
            content_type: h("content-type").unwrap_or_default(),
            body: Box::new(r),
        })
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub url: String,
    pub status: u16,
    pub body: Vec<u8>,
    pub content_type: String,
    pub fetched_at: f64,
    pub attempts: u32,
}

impl Response {
    pub fn sha256(&self) -> String {
        sha256(&self.body)
    }
}

/// Counting semaphore.
struct Sem(Mutex<usize>, Condvar);

impl Sem {
    fn new(n: usize) -> Self {
        Sem(Mutex::new(n), Condvar::new())
    }
    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        let mut n = self
            .1
            .wait_while(self.0.lock().unwrap(), |n| *n == 0)
            .unwrap();
        *n -= 1;
        drop(n);
        let out = f();
        *self.0.lock().unwrap() += 1;
        self.1.notify_one();
        out
    }
}

type Shared = Arc<OnceLock<Result<Arc<Response>, Error>>>;

pub struct Transport {
    client: Box<dyn Client>,
    total: Sem,
    per_host: usize,
    hosts: Mutex<HashMap<String, Arc<Sem>>>,
    attempts: u32,
    budget: u64,
    pub requests: AtomicU64,
    pub bytes: AtomicU64,
    pub retries: AtomicU64,
    inflight: Mutex<HashMap<String, Shared>>,
    allowed: BTreeSet<String>,
    /// Backoff wait in seconds; tests replace it.
    pub sleep: Box<dyn Fn(f64) + Send + Sync>,
}

impl Transport {
    /// The network client: OS trust store, 60 s per request, no automatic redirects.
    pub fn new() -> R<Self> {
        let c = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(60))
            .user_agent(UA)
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(8)
            .build()
            .map_err(|e| Error::Io(e.to_string()))?;
        Ok(Self::with(Box::new(Wire(c)), 100 << 20))
    }

    /// Policy over any client, with a session transfer budget in bytes.
    pub fn with(client: Box<dyn Client>, budget: u64) -> Self {
        Transport {
            client,
            total: Sem::new(8),
            per_host: 2,
            hosts: Mutex::default(),
            attempts: 3,
            budget,
            requests: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            retries: AtomicU64::new(0),
            inflight: Mutex::default(),
            allowed: registry::allowed_hosts(),
            sleep: Box::new(|s| std::thread::sleep(Duration::from_secs_f64(s))),
        }
    }

    pub fn get(&self, url: &str) -> R<Arc<Response>> {
        self.request("GET", url, None)
    }

    /// WDS read methods are POST; they are read-only and so safe to retry.
    pub fn post(&self, url: &str, payload: &Value) -> R<Arc<Response>> {
        self.request("POST", url, Some(payload))
    }

    /// A successful response; identical concurrent calls share one transfer.
    pub fn request(&self, method: &str, url: &str, payload: Option<&Value>) -> R<Arc<Response>> {
        let key = format!("{method} {url} {}", payload.map_or("null".into(), py::key));
        let cell = self
            .inflight
            .lock()
            .unwrap()
            .entry(key.clone())
            .or_default()
            .clone();
        let mut owner = false;
        let out = cell.get_or_init(|| {
            owner = true;
            self.send(method, url, payload).map(Arc::new)
        });
        if owner {
            self.inflight.lock().unwrap().remove(&key);
        }
        out.clone()
    }

    fn check(&self, url: &str) -> R<String> {
        let u =
            reqwest::Url::parse(url).map_err(|e| Error::Invalid(format!("bad URL {url}: {e}")))?;
        let host = u.host_str().unwrap_or("").to_string();
        if u.scheme() != "https" || !self.allowed.contains(&host) {
            return Err(Error::Unavailable(format!(
                "host '{host}' is not a reviewed free source"
            )));
        }
        Ok(host)
    }

    fn send(&self, method: &str, url: &str, payload: Option<&Value>) -> R<Response> {
        let (mut method, mut url, mut payload) =
            (method.to_string(), url.to_string(), payload.cloned());
        for _ in 0..5 {
            let host = self.check(&url)?;
            match self.attempt(&method, &url, payload.as_ref(), &host)? {
                Ok(r) => return Ok(r),
                Err((status, location)) => {
                    url = reqwest::Url::parse(&url)
                        .and_then(|u| u.join(&location))
                        .map_err(|e| Error::Unavailable(e.to_string()))?
                        .into();
                    if status == 303 {
                        (method, payload) = ("GET".into(), None);
                    }
                }
            }
        }
        Err(Error::Unavailable(format!("too many redirects from {url}")))
    }

    /// Ok(response), or Err((status, location)) for a redirect the caller follows.
    fn attempt(
        &self,
        method: &str,
        url: &str,
        payload: Option<&Value>,
        host: &str,
    ) -> R<Result<Response, (u16, String)>> {
        let sem = self
            .hosts
            .lock()
            .unwrap()
            .entry(host.to_string())
            .or_insert_with(|| Arc::new(Sem::new(self.per_host)))
            .clone();
        let mut last = String::new();
        for k in 1..=self.attempts {
            let mut wait = 0.0;
            let done = self.total.hold(|| {
                sem.hold(|| -> R<Option<Result<Response, (u16, String)>>> {
                    let mut r = match self.client.send(method, url, payload) {
                        Ok(r) => r,
                        Err(e) => {
                            last = e;
                            return Ok(None);
                        }
                    };
                    self.requests.fetch_add(1, Relaxed);
                    if REDIRECT.contains(&r.status) {
                        return Ok(Some(Err((r.status, r.location))));
                    }
                    if RETRY.contains(&r.status) {
                        last = format!("HTTP {}", r.status);
                        wait = r
                            .retry_after
                            .as_deref()
                            .and_then(|v| v.trim().parse::<f64>().ok())
                            .map_or(0.0, |v| v.min(30.0));
                        return Ok(None);
                    }
                    let mut body = vec![];
                    let mut buf = vec![0u8; 1 << 16];
                    loop {
                        let n = match r.body.read(&mut buf) {
                            Ok(n) => n,
                            Err(e) => {
                                last = e.to_string();
                                return Ok(None);
                            }
                        };
                        if n == 0 {
                            break;
                        }
                        if self.bytes.fetch_add(n as u64, Relaxed) + n as u64 > self.budget {
                            return Err(Error::Unavailable(format!(
                                "session transfer budget {} bytes exceeded",
                                self.budget
                            )));
                        }
                        body.extend_from_slice(&buf[..n]);
                    }
                    if r.status >= 400 {
                        return Err(Error::Unavailable(format!("HTTP {} from {host}", r.status)));
                    }
                    Ok(Some(Ok(Response {
                        url: url.into(),
                        status: r.status,
                        body,
                        content_type: r.content_type,
                        fetched_at: now(),
                        attempts: k,
                    })))
                })
            })?;
            if let Some(r) = done {
                return Ok(r);
            }
            if k < self.attempts {
                self.retries.fetch_add(1, Relaxed);
                let backoff = 0.5 * 2f64.powi(k as i32 - 1) * (1.0 + jitter());
                (self.sleep)(if wait > 0.0 { wait } else { backoff }.min(30.0));
            }
        }
        Err(Error::Unavailable(format!(
            "{host}: {last} after {} attempts",
            self.attempts
        )))
    }
}

/// Uniform-ish draw in [0, 1) from the clock's sub-second bits; backoff only needs decorrelation.
fn jitter() -> f64 {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    (n.wrapping_mul(2_654_435_761) % 1_000_000) as f64 / 1e6
}
