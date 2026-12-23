//! ledger.csv records the state of each pinned upstream operation (DESIGN.md appendix) in this port.
//!
//! States:
//!     supported    implemented here with an offline test or the `live` check named in `test`
//!     replaced     a different local operation with documented semantic differences (`note`)
//!     merged       served by a shared reader whose live check passed for the same portal, collection or API; no
//!                  operation-specific test yet
//!     pending      route unknown, unreviewed host or not implemented
//!     unavailable  the source failed from this network on 2026-12-16 (`note`)
use regex::Regex;
use std::{collections::BTreeSet, fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// (family, operation) in appendix order; each family's stated count must match the operations it lists.
fn inventory() -> Vec<(String, String)> {
    let text = fs::read_to_string(root().join("DESIGN.md"))
        .unwrap()
        .replace("\r\n", "\n");
    let text = text.split_once("## Appendix").unwrap().1;
    let fam = Regex::new(r"### (\w+) \((\d+)\)\n\n(.+?)\n").unwrap();
    let op = Regex::new(r"`(\w+)`").unwrap();
    let mut out = vec![];
    for m in fam.captures_iter(text) {
        let ops: Vec<&str> = op
            .captures_iter(&m[3])
            .map(|o| o.get(1).unwrap().as_str())
            .collect();
        assert_eq!(
            ops.len(),
            m[2].parse::<usize>().unwrap(),
            "{}: appendix count",
            &m[1]
        );
        out.extend(ops.into_iter().map(|o| (m[1].to_string(), o.to_string())));
    }
    out
}

// Ledger covers the pinned inventory.
#[test]
fn inventory_ledger() {
    let mut r = csv::Reader::from_path(root().join("ledger.csv")).unwrap();
    let rows: Vec<csv::StringRecord> = r.records().map(Result::unwrap).collect();
    let ops: Vec<(String, String)> = rows
        .iter()
        .map(|x| (x[0].to_string(), x[1].to_string()))
        .collect();
    assert_eq!(
        ops.len(),
        295,
        "ledger does not cover the 295 pinned operations"
    );
    assert_eq!(ops, inventory());
    let states = ["supported", "replaced", "merged", "pending", "unavailable"];
    let fns = Regex::new(r"fn (\w+)\(").unwrap();
    let defined: BTreeSet<String> = fs::read_dir(root().join("tests"))
        .unwrap()
        .filter_map(|e| fs::read_to_string(e.unwrap().path()).ok())
        .flat_map(|t| {
            fns.captures_iter(&t)
                .map(|c| c[1].to_string())
                .collect::<Vec<_>>()
        })
        .collect();
    for x in &rows {
        assert!(states.contains(&&x[2]), "{}: state {}", &x[1], &x[2]);
        for t in x[4].split("; ").filter(|t| !t.is_empty()) {
            assert!(defined.contains(t), "{}: test {t} does not exist", &x[1]);
        }
        if &x[2] == "supported" {
            assert!(!x[4].is_empty(), "{}: supported without a test", &x[1]);
        }
    }
}
