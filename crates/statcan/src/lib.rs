//! Statistics Canada retrieval shared by the apps: HTTP with retries (`net`), a validated
//! download cache with provenance (`cache`), full-table CSV access (`Table`) and paged map-service
//! queries (`arcgis`).
//! Legend: p path; d JSON document.
pub mod arcgis;
pub mod cache;
pub mod net;
mod table;

pub use table::{Row, Table, number};

use serde_json::Value;
use std::{error::Error, fs, path::Path};

pub type E = Box<dyn Error>;

pub fn read(p: impl AsRef<Path>) -> Result<Value, E> {
    Ok(serde_json::from_slice(&fs::read(p)?)?)
}

/// Write JSON through a temporary file, so a failed run leaves the accepted artifact intact.
pub fn write(p: impl AsRef<Path>, d: &Value) -> Result<(), E> {
    let p = p.as_ref();
    if let Some(d) = p.parent() {
        fs::create_dir_all(d)?;
    }
    let t = p.with_extension("json.pending");
    fs::write(&t, serde_json::to_vec(d)?)?;
    fs::rename(t, p)?;
    Ok(())
}
