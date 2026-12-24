mod common;

use canada_data::{
    graph::{self, Evidence},
    health::{affected_products, authorization, lots, notice_id, scope_assertions},
};
use common::{Fake, fix, ok_json, reply, session, tmp};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

const LOTS: [&str; 2] = ["lot:02510375/XQ3025001A", "lot:02510375/XQ3025004A"];
const VIA: [&str; 2] = ["scope", "registered_product"];
const EV: Evidence = Evidence {
    blob: "x",
    url: "u",
    locator: "l",
    retrieved_at: 0.0,
    method: "m",
};

fn html() -> String {
    std::fs::read_to_string(fix("recall_81816.html")).unwrap()
}

fn p(x: &[(&str, &str)]) -> Vec<(String, String)> {
    canada_data::kv(x)
}

// Affected products table parses din and two lots.
#[test]
fn test_affected_din_and_lots() {
    let rows = affected_products(&html());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["Market Authorization"], "DIN 02510375");
    assert_eq!(
        lots(rows[0]["Lot"].as_str().unwrap()),
        ["XQ3025001A", "XQ3025004A"]
    );
    assert_eq!(authorization("DIN 02510375").unwrap(), "din:02510375");
    assert_eq!(
        notice_id("ra81816").unwrap(),
        ("RA-81816".to_string(), 81816)
    );
}

/// A recall traces to its lots and its registered product.
#[test]
fn test_trace() {
    let (f, d) = (Fake::new(), tmp("trace"));
    let t = session(&f, &d, "prefer_fresh")
        .trace("recall:RA-81816", &VIA, 2, 1000)
        .unwrap();
    assert_eq!(t.entities("lot:"), LOTS);
    assert_eq!(t.entities("dpd:"), ["dpd:99960"]);
    assert_eq!(
        t.assertions.iter().filter(|a| a["type"] == "scope").count(),
        2
    );
    let reg = t
        .assertions
        .iter()
        .find(|a| a["type"] == "registered_product")
        .unwrap();
    assert_eq!(reg["attrs"]["brand_name"], "AURO-CANAGLIFLOZIN");
    assert_eq!(reg["evidence"][0]["locator"], "$[0]");
    // both scope rows cite the same table row of the same notice blob
    let ev: Vec<&Value> = t
        .assertions
        .iter()
        .filter(|a| a["type"] == "scope")
        .map(|a| &a["evidence"][0])
        .collect();
    assert_eq!(
        ev.iter()
            .map(|e| e["blob"].as_str().unwrap())
            .collect::<BTreeSet<_>>()
            .len(),
        1
    );
    let rows: BTreeSet<&str> = ev
        .iter()
        .map(|e| e["locator"].as_str().unwrap().split(',').next().unwrap())
        .collect();
    assert_eq!(rows, BTreeSet::from(["affected-products row 1"]));
    assert!(t.evidence().contains("recalls-rappels.canada.ca"));
}

/// Reload is idempotent and offline trace uses store.
#[test]
fn test_reload() {
    let (f, d) = (Fake::new(), tmp("reload"));
    let s = session(&f, &d, "prefer_fresh");
    s.trace("recall:RA-81816", &VIA, 2, 1000).unwrap();
    let n = f.count();
    s.load_recall("RA-81816").unwrap();
    assert_eq!(
        s.store.q("select count(*) from assertion", []).unwrap()[0][0],
        3
    );
    let off = session(&f, &d, "offline");
    assert_eq!(
        off.trace("recall:RA-81816", &VIA, 2, 1000)
            .unwrap()
            .entities("lot:"),
        LOTS
    );
    assert_eq!(f.count(), n);
}

// Negative fixture other row lot never joins.
#[test]
fn test_other_row_lot() {
    let extra = "<tr class=\"even\"><td data-label=\"Brand\"><p>Product B</p></td><td><p>Product B</p></td>\
                 <td><p>DIN 09999999</p></td><td><p>Tablet</p></td><td><p>B 10mg</p></td><td><p>LOTC</p></td></tr>";
    let page = html().replacen("</tbody>", &format!("{extra}</tbody>"), 1);
    let (f, d) = (Fake::new(), tmp("negative"));
    f.route(
        "https://recalls-rappels.canada.ca/en/alert-recall/auro-canagliflozin",
        move |_| reply(200, page.as_bytes(), &[("content-type", "text/html")]),
    );
    let s = session(&f, &d, "prefer_fresh");
    s.load_recall("RA-81816").unwrap();
    assert_eq!(
        s.trace("din:02510375", &["scope"], 1, 1000)
            .unwrap()
            .entities("lot:"),
        LOTS
    );
    // a join on the notice alone would wrongly include LOTC
    let by_notice = s
        .trace("recall:RA-81816", &["scope"], 1, 1000)
        .unwrap()
        .entities("lot:");
    assert!(by_notice.contains(&"lot:09999999/LOTC".to_string()));
    assert_eq!(by_notice.len(), 3);
}

/// Changed payload supersedes and keeps history.
#[test]
fn test_supersede() {
    let (f, d) = (Fake::new(), tmp("supersede"));
    let s = session(&f, &d, "prefer_fresh");
    let v1 = s.load_product("02510375").unwrap().remove(0);
    let mut changed: Value =
        serde_json::from_slice(&std::fs::read(fix("dpd_drugproduct_02510375.json")).unwrap())
            .unwrap();
    changed[0]["last_update_date"] = json!("2026-12-01");
    f.route(
        "https://health-products.canada.ca/api/drug/drugproduct/",
        move |_| ok_json(&changed),
    );
    s.store.exec("delete from response", []).unwrap(); // force a refetch
    let v2 = s.load_product("02510375").unwrap().remove(0);
    assert_ne!(v1, v2);
    assert_eq!(
        s.store
            .q("select superseded_by from assertion where version=?", [&v1])
            .unwrap()[0][0],
        json!(v2)
    );
    assert_eq!(
        graph::touching(&s.store, "din:02510375", &["registered_product"]).unwrap(),
        [v2]
    );
}

/// Scope rows without lots record unknown coverage.
#[test]
fn test_lot_coverage() {
    let row = |a: &str, l: &str| -> Map<String, Value> {
        [("Market Authorization", a), ("Lot", l)]
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect()
    };
    let out = scope_assertions(
        "RA-1",
        &[row("NPN 80012345", ""), row("DIN 00012345", "All lots")],
    );
    assert_eq!(
        out.iter()
            .map(|o| o.2["lot_coverage"].clone())
            .collect::<Vec<_>>(),
        [json!("unknown"), json!("all")]
    );
    assert_eq!(
        out[0].1,
        p(&[("notice", "recall:RA-1"), ("product", "npn:80012345")])
    );
}

/// Role multiplicity is enforced.
#[test]
fn test_role_multiplicity() {
    let (f, d) = (Fake::new(), tmp("roles"));
    let s = session(&f, &d, "prefer_fresh");
    let none = Map::new();
    assert!(
        graph::assert(
            &s.store,
            "scope",
            "k",
            &p(&[("notice", "recall:RA-1")]),
            &none,
            &EV,
            0.0
        )
        .is_err()
    );
    let four = p(&[
        ("notice", "a"),
        ("product", "b"),
        ("lot", "c"),
        ("lot", "d"),
    ]);
    assert!(graph::assert(&s.store, "scope", "k", &four, &none, &EV, 0.0).is_err());
}

/// Hub is reported and not expanded.
#[test]
fn test_hub() {
    let (f, d) = (Fake::new(), tmp("hub"));
    let s = session(&f, &d, "prefer_fresh");
    let none = Map::new();
    for i in 0..30 {
        graph::assert(
            &s.store,
            "scope",
            &format!("k{i}"),
            &p(&[("notice", "recall:HUB"), ("product", &format!("din:{i}"))]),
            &none,
            &EV,
            0.0,
        )
        .unwrap();
    }
    graph::assert(
        &s.store,
        "scope",
        "x",
        &p(&[("notice", "recall:SMALL"), ("product", "din:0")]),
        &none,
        &EV,
        0.0,
    )
    .unwrap();
    let mut blocked = BTreeSet::new();
    let (out, _) = graph::trace(
        &s.store,
        "din:0",
        &["scope"],
        2,
        1000,
        &mut |_| Ok(()),
        10,
        &mut blocked,
    )
    .unwrap();
    assert_eq!(blocked, BTreeSet::from(["recall:HUB".to_string()]));
    assert_eq!(out.len(), 2); // din:0's own two assertions, no expansion through the hub
    let (out, _) = graph::trace(
        &s.store,
        "recall:HUB",
        &["scope"],
        1,
        1000,
        &mut |_| Ok(()),
        10,
        &mut BTreeSet::new(),
    )
    .unwrap();
    assert_eq!(out.len(), 30); // the start entity is always expanded
}
