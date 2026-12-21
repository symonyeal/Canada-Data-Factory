//! Free Canadian public data from a terminal or SQL, with local evidence and replay.
//!
//! A [`session::Session`] validates a request, plans it against what the local [`store::Store`] already
//! covers, fetches only the uncovered intervals through [`transport::Transport`], commits immutable Parquet
//! partitions and returns the rows with their evidence. Recall notices and product registrations become typed
//! assertions in [`graph`]. The `canada` binary is the command-line shell over the same session.
//!
//! Text that is hashed or used as a cache key is written by [`py`] exactly as Python's `json.dumps` wrote it,
//! so stores built by the earlier Python version stay valid.
pub mod cli;
pub mod graph;
pub mod health;
pub mod protocols;
pub mod registry;
pub mod series;
pub mod session;
pub mod store;
pub mod transport;

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;

/// Failures, each with the exit code the command line reports.
#[derive(Debug, Clone)]
pub enum Error {
    /// The request is malformed or names an unknown dataset, pin or option (exit 2).
    Invalid(String),
    /// Required inputs are missing under the current policy; the value lists them (exit 3).
    Incomplete(String, Value),
    /// The source could not supply the request within policy (exit 4).
    Unavailable(String),
    /// A stored artifact no longer matches its recorded hash, or is missing (exit 5).
    Integrity(String),
    /// The response does not match the request, or a paged walk repeated itself (exit 1).
    Source(String),
    /// Local I/O or engine failure (exit 1).
    Io(String),
}

impl Error {
    pub fn code(&self) -> i32 {
        match self {
            Error::Invalid(_) => 2,
            Error::Incomplete(..) => 3,
            Error::Unavailable(_) => 4,
            Error::Integrity(_) => 5,
            Error::Source(_) | Error::Io(_) => 1,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Error::Invalid(_) => "InvalidRequest",
            Error::Incomplete(..) => "Incomplete",
            Error::Unavailable(_) => "Unavailable",
            Error::Integrity(_) => "IntegrityError",
            Error::Source(_) => "SourceError",
            Error::Io(_) => "Error",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Invalid(m)
            | Error::Incomplete(m, _)
            | Error::Unavailable(m)
            | Error::Integrity(m)
            | Error::Source(m)
            | Error::Io(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

macro_rules! io_from {
    ($($t:ty),*) => {$(impl From<$t> for Error {
        fn from(e: $t) -> Self { Error::Io(e.to_string()) }
    })*};
}
io_from!(
    std::io::Error,
    rusqlite::Error,
    duckdb::Error,
    serde_json::Error,
    csv::Error
);

pub type R<T> = Result<T, Error>;

pub fn sha256(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// `[(k, v)]` from string pairs, for query builders.
pub fn kv(p: &[(&str, &str)]) -> Vec<(String, String)> {
    p.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Python-compatible text: `json.dumps`, `repr(float)`, `str(value)`, `quote` and `urlencode`.
pub mod py {
    use serde_json::Value;
    use std::fmt::Write;

    /// `json.dumps(v, sort_keys=sort, ensure_ascii=ascii, indent=ind)`: separators `", "` and `": "`
    /// without indent, `","` and `": "` with it.
    pub fn dumps(v: &Value, sort: bool, ascii: bool, ind: Option<usize>) -> String {
        let mut s = String::new();
        write(&mut s, v, sort, ascii, ind, 0);
        s
    }

    /// `json.dumps(v, sort_keys=True)`: the form behind every hash and cache key.
    pub fn key(v: &Value) -> String {
        dumps(v, true, true, None)
    }

    fn write(s: &mut String, v: &Value, sort: bool, ascii: bool, ind: Option<usize>, lvl: usize) {
        let pad = |l: usize| {
            ind.map(|n| format!("\n{}", " ".repeat(n * l)))
                .unwrap_or_default()
        };
        let comma = if ind.is_some() { "," } else { ", " };
        match v {
            Value::Null => s.push_str("null"),
            Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => s.push_str(&number(n)),
            Value::String(t) => string(s, t, ascii),
            Value::Array(a) if a.is_empty() => s.push_str("[]"),
            Value::Object(m) if m.is_empty() => s.push_str("{}"),
            Value::Array(a) => {
                s.push('[');
                for (i, x) in a.iter().enumerate() {
                    s.push_str(if i > 0 { comma } else { "" });
                    s.push_str(&pad(lvl + 1));
                    write(s, x, sort, ascii, ind, lvl + 1);
                }
                s.push_str(&pad(lvl));
                s.push(']');
            }
            Value::Object(m) => {
                let mut kv: Vec<_> = m.iter().collect();
                if sort {
                    kv.sort_by(|a, b| a.0.cmp(b.0));
                }
                s.push('{');
                for (i, (k, x)) in kv.into_iter().enumerate() {
                    s.push_str(if i > 0 { comma } else { "" });
                    s.push_str(&pad(lvl + 1));
                    string(s, k, ascii);
                    s.push_str(": ");
                    write(s, x, sort, ascii, ind, lvl + 1);
                }
                s.push_str(&pad(lvl));
                s.push('}');
            }
        }
    }

    fn string(s: &mut String, t: &str, ascii: bool) {
        s.push('"');
        for c in t.chars() {
            match c {
                '"' => s.push_str("\\\""),
                '\\' => s.push_str("\\\\"),
                '\n' => s.push_str("\\n"),
                '\r' => s.push_str("\\r"),
                '\t' => s.push_str("\\t"),
                '\u{8}' => s.push_str("\\b"),
                '\u{c}' => s.push_str("\\f"),
                c if (c as u32) < 0x20 || (ascii && (c as u32) > 0x7e) => {
                    let mut b = [0u16; 2];
                    for u in c.encode_utf16(&mut b) {
                        let _ = write!(s, "\\u{u:04x}");
                    }
                }
                c => s.push(c),
            }
        }
        s.push('"');
    }

    fn number(n: &serde_json::Number) -> String {
        match n.as_f64() {
            Some(f) if !(n.is_i64() || n.is_u64()) => float(f),
            _ => n.to_string(),
        }
    }

    /// `repr(f)`: shortest round-trip digits; exponent form, as `1e+16` or `1e-05`, outside 1e-4 <= |f| < 1e16.
    pub fn float(f: f64) -> String {
        let d = format!("{f:?}");
        match d.split_once('e') {
            Some((m, e)) => {
                let (sign, digits) = e.strip_prefix('-').map_or(("+", e), |x| ("-", x));
                format!("{m}e{sign}{digits:0>2}")
            }
            None => d,
        }
    }

    /// `str(x)` of a parsed JSON value.
    pub fn str(v: &Value) -> String {
        match v {
            Value::Null => "None".into(),
            Value::Bool(b) => (if *b { "True" } else { "False" }).into(),
            Value::String(s) => s.clone(),
            Value::Number(n) => number(n),
            _ => dumps(v, false, false, None),
        }
    }

    /// `urllib.parse.quote(t, safe)`: ASCII letters, digits, `_.-~` and `safe` kept, other bytes as %XX.
    pub fn quote(t: &str, safe: &str) -> String {
        let mut s = String::new();
        for b in t.bytes() {
            if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || safe.as_bytes().contains(&b) {
                s.push(b as char);
            } else {
                let _ = write!(s, "%{b:02X}");
            }
        }
        s
    }

    /// `urllib.parse.urlencode(q)`: `quote_plus` on keys and values.
    pub fn urlencode(q: &[(String, String)]) -> String {
        let plus = |t: &str| quote(t, " ").replace(' ', "+");
        q.iter()
            .map(|(k, v)| format!("{}={}", plus(k), plus(v)))
            .collect::<Vec<_>>()
            .join("&")
    }

    /// `{**base, **extra}` on ordered pairs: an existing key keeps its place and takes the new value.
    pub fn merge(
        mut base: Vec<(String, String)>,
        extra: &[(String, String)],
    ) -> Vec<(String, String)> {
        for (k, v) in extra {
            match base.iter_mut().find(|(b, _)| b == k) {
                Some(x) => x.1 = v.clone(),
                None => base.push((k.clone(), v.clone())),
            }
        }
        base
    }
}
