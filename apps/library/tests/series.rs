mod common;

use canada_data::{
    Error,
    series::{Row, valet_parse, wds_parse},
    session::{fx, query, vectors},
    store::{date, uncovered},
};
use common::{Fake, fix, ok_json, session, tmp};
use serde_json::json;
use std::sync::atomic::Ordering::Relaxed;

fn row(s: &str, d: &str, v: &str) -> Row {
    (s.into(), d.into(), Some(v.into()), None)
}

fn four() -> Vec<Row> {
    vec![
        row("FXEURCAD", "2024-01-03", "1.4577"),
        row("FXEURCAD", "2024-01-04", "1.4623"),
        row("FXUSDCAD", "2024-01-03", "1.3356"),
        row("FXUSDCAD", "2024-01-04", "1.3354"),
    ]
}

fn usd_eur() -> canada_data::session::Series {
    fx(&["FXUSDCAD", "FXEURCAD"], "2024-01-03", "2024-01-04")
}

fn s(x: &[&str]) -> Vec<String> {
    x.iter().map(|x| x.to_string()).collect()
}

/// Recorded valet fixture parses to four exact cells.
#[test]
fn test_valet() {
    let (mut rows, meta) = valet_parse(
        &std::fs::read(fix("valet_fx_2024-01-03_04.json")).unwrap(),
        &s(&["FXUSDCAD", "FXEURCAD"]),
        "2024-01-03",
        "2024-01-04",
    )
    .unwrap();
    rows.sort();
    assert_eq!(rows, four());
    assert_eq!(meta["FXUSDCAD"]["unit"], "Canadian dollars per US dollar");
}

/// After a cold request, a second process on the fresh store sends nothing.
#[test]
fn test_warm_cache() {
    let (f, d) = (Fake::new(), tmp("cold"));
    let r = session(&f, &d, "prefer_fresh")
        .fetch(&[usd_eur()], None)
        .unwrap()
        .remove(0);
    assert_eq!(r.rows(), four());
    assert_eq!(f.count(), 1);
    // a second session over the same store stands in for a fresh process
    let r2 = session(&f, &d, "prefer_fresh")
        .fetch(
            &[fx(&["FXEURCAD", "FXUSDCAD"], "2024-01-03", "2024-01-04")],
            None,
        )
        .unwrap()
        .remove(0);
    assert_eq!(r2.rows(), four());
    assert_eq!((f.count(), r2.decision.as_str()), (1, "local"));
}

/// Twenty concurrent callers cause one request.
#[test]
fn test_concurrent_fetch() {
    let (f, d) = (Fake::new(), tmp("twenty"));
    *f.delay.lock().unwrap() = 0.2;
    let s = session(&f, &d, "prefer_fresh");
    let out: Vec<Vec<Row>> = std::thread::scope(|sc| {
        let h: Vec<_> = (0..20)
            .map(|_| sc.spawn(|| s.fetch(&[usd_eur()], None).unwrap().remove(0).rows()))
            .collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(out.iter().all(|o| *o == four()));
    assert_eq!(f.count(), 1);
    assert_eq!(s.http().unwrap().retries.load(Relaxed), 0);
}

/// Two sessions on one store coordinate through the lease.
#[test]
fn test_lease() {
    let (f, d) = (Fake::new(), tmp("lease"));
    *f.delay.lock().unwrap() = 0.2;
    let (a, b) = (
        session(&f, &d, "prefer_fresh"),
        session(&f, &d, "prefer_fresh"),
    );
    let req = fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04");
    let (x, y) = std::thread::scope(|sc| {
        let h1 = sc.spawn(|| {
            a.fetch(std::slice::from_ref(&req), None)
                .unwrap()
                .remove(0)
                .rows()
        });
        let h2 = sc.spawn(|| {
            b.fetch(std::slice::from_ref(&req), None)
                .unwrap()
                .remove(0)
                .rows()
        });
        (h1.join().unwrap(), h2.join().unwrap())
    });
    assert_eq!(x, y);
    assert_eq!(f.count(), 1);
}

/// Compatible requests merge into one, and each caller gets its own projection.
#[test]
fn test_batch() {
    let (f, d) = (Fake::new(), tmp("batch"));
    let s = session(&f, &d, "prefer_fresh");
    let r = s
        .fetch(
            &[
                fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04"),
                fx(&["FXEURCAD"], "2024-01-03", "2024-01-04"),
            ],
            None,
        )
        .unwrap();
    assert_eq!(f.count(), 1);
    assert!(f.call(0).contains("FXEURCAD,FXUSDCAD"));
    assert_eq!(
        r[0].rows().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
        ["FXUSDCAD"; 2]
    );
    assert_eq!(
        r[1].rows().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
        ["FXEURCAD"; 2]
    );
    s.fetch(&[fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")], None)
        .unwrap();
    assert_eq!(f.count(), 1);
}

/// Missing series fetched alone.
#[test]
fn test_missing_series() {
    let (f, d) = (Fake::new(), tmp("missing"));
    let s = session(&f, &d, "prefer_fresh");
    s.fetch(&[fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")], None)
        .unwrap();
    let r = s.fetch(&[usd_eur()], None).unwrap().remove(0);
    assert_eq!(f.count(), 2);
    assert!(f.call(1).contains("/FXEURCAD/"));
    assert_eq!(r.rows(), four());
}

/// Overlap fetches only the uncovered interval.
#[test]
fn test_overlap() {
    let (f, d) = (Fake::new(), tmp("overlap"));
    let s = session(&f, &d, "prefer_fresh");
    s.fetch(&[fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")], None)
        .unwrap();
    let r = s
        .fetch(&[fx(&["FXUSDCAD"], "2024-01-01", "2024-01-10")], None)
        .unwrap()
        .remove(0);
    let calls: Vec<String> = (1..f.count()).map(|i| f.call(i)).collect();
    assert!(
        calls
            .iter()
            .any(|c| c.contains("start_date=2024-01-01&end_date=2024-01-02"))
    );
    assert!(
        calls
            .iter()
            .any(|c| c.contains("start_date=2024-01-05&end_date=2024-01-10"))
    );
    assert_eq!(f.count(), 3);
    assert_eq!(
        r.rows().iter().map(|x| x.1.as_str()).collect::<Vec<_>>(),
        [
            "2024-01-03",
            "2024-01-04",
            "2024-01-05",
            "2024-01-08",
            "2024-01-09",
            "2024-01-10"
        ]
    );
}

/// Offline miss names the interval and sends nothing.
#[test]
fn test_offline_miss() {
    let (f, d) = (Fake::new(), tmp("offline"));
    match session(&f, &d, "offline").fetch(&[fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")], None) {
        Err(Error::Incomplete(_, m)) => {
            assert_eq!(m, json!([[["FXUSDCAD"], "2024-01-03", "2024-01-04"]]))
        }
        _ => panic!("expected Incomplete"),
    }
    assert_eq!(f.count(), 0);
}

/// Expired offline needs allow stale.
#[test]
fn test_allow_stale() {
    let (f, d) = (Fake::new(), tmp("stale"));
    let req = [fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")];
    session(&f, &d, "prefer_fresh").fetch(&req, None).unwrap();
    let mut s = session(&f, &d, "allow_stale");
    s.clock = Box::new(|| 4e9); // far future: everything stored is stale
    assert_eq!(s.fetch(&req, None).unwrap()[0].requests, 0);
    assert_eq!(f.count(), 1);
}

#[test]
fn test_pin_replay_and_revision() {
    let (f, d) = (Fake::new(), tmp("pin"));
    let mut s = session(&f, &d, "prefer_fresh");
    let r = s.fetch(&[usd_eur()], None).unwrap().remove(0);
    s.pin("january-rates", &r).unwrap();
    f.valet
        .lock()
        .unwrap()
        .get_mut("FXUSDCAD")
        .unwrap()
        .insert("2024-01-04".into(), "1.3399".into()); // publisher revision
    let real = (s.clock)();
    s.clock = Box::new(move || real + 3.0 * 86_400.0);
    let dd = s.diff("january-rates", "latest").unwrap();
    assert_eq!(
        dd["changed"],
        json!([[["FXUSDCAD", "2024-01-04"], "1.3354", "1.3399"]])
    );
    assert_eq!(
        (dd["added"].clone(), dd["removed"].clone()),
        (json!([]), json!([]))
    );
    assert_eq!(s.replay("january-rates").unwrap().rows(), four()); // old pin still reproduces old values
    let rev = s.revisions(Some("boc.valet")).unwrap();
    assert_eq!(
        rev.iter()
            .map(|x| (x[1].clone(), x[2].clone(), x[3].clone(), x[4].clone()))
            .collect::<Vec<_>>(),
        [(
            json!("FXUSDCAD"),
            json!("2024-01-04"),
            json!("1.3354"),
            json!("1.3399")
        )]
    );
}

/// Replay is offline and detects tampering.
#[test]
fn test_tampering() {
    let (f, d) = (Fake::new(), tmp("tamper"));
    let s = session(&f, &d, "prefer_fresh");
    s.pin(
        "p",
        &s.fetch(&[fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")], None)
            .unwrap()[0],
    )
    .unwrap();
    let off = session(&f, &d, "offline");
    let n = f.count();
    assert_eq!(
        off.replay("p").unwrap().rows(),
        [
            row("FXUSDCAD", "2024-01-03", "1.3356"),
            row("FXUSDCAD", "2024-01-04", "1.3354")
        ]
    );
    assert_eq!(f.count(), n);
    let rel = off.store.q("select path from partition", []).unwrap()[0][0]
        .as_str()
        .unwrap()
        .to_string();
    let p = off.store.root.join(rel);
    let mut b = std::fs::read(&p).unwrap();
    let k = b.len() - 8;
    b[k..].copy_from_slice(b"tampered");
    std::fs::write(&p, b).unwrap();
    assert!(matches!(off.replay("p"), Err(Error::Integrity(_))));
}

/// Interrupted write keeps previous state.
#[test]
fn test_interrupted_write() {
    let (f, d) = (Fake::new(), tmp("interrupt"));
    let s = session(&f, &d, "prefer_fresh");
    s.fetch(&[fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")], None)
        .unwrap();
    let count = |sql: &str| s.store.q(sql, []).unwrap()[0][0].as_i64().unwrap();
    let before = count("select count(*) from partition");
    s.store.fail_before_commit.store(true, Relaxed);
    assert!(matches!(
        s.fetch(&[fx(&["FXEURCAD"], "2024-01-03", "2024-01-04")], None),
        Err(Error::Io(_))
    ));
    assert_eq!(count("select count(*) from partition"), before);
    assert_eq!(
        count("select count(*) from coverage where series='FXEURCAD'"),
        0
    );
    let off = session(&f, &d, "offline");
    assert_eq!(
        off.fetch(&[fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")], None)
            .unwrap()[0]
            .obs
            .len(),
        2
    );
    assert!(s.store.gc().unwrap() > 0); // the orphaned file is collected
}

/// Invalid requests fail before io.
#[test]
fn test_invalid_request() {
    let (f, d) = (Fake::new(), tmp("invalid"));
    let s = session(&f, &d, "prefer_fresh");
    for bad in [
        fx(&[], "2024-01-03", "2024-01-04"),
        fx(&["FXUSDCAD"], "2024-01-05", "2024-01-04"),
        fx(&["FXUSDCAD"], "2024-13-01", "2024-01-04"),
        vectors(&["vX"], "2024-01-01", "2024-02-01"),
    ] {
        assert!(matches!(s.fetch(&[bad], None), Err(Error::Invalid(_))));
    }
    assert_eq!(f.count(), 0);
}

/// Explain works offline and shows one merged request.
#[test]
fn test_explain() {
    let (f, d) = (Fake::new(), tmp("explain"));
    let p = session(&f, &d, "prefer_fresh")
        .explain(&[
            fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04"),
            fx(&["FXEURCAD"], "2024-01-03", "2024-01-04"),
        ])
        .unwrap();
    assert_eq!(p["estimated_requests"], 1);
    assert_eq!(p["remote"][0]["series"], json!(["FXEURCAD", "FXUSDCAD"]));
    assert_eq!(f.count(), 0);
}

/// Csv export carries manifest.
#[test]
fn test_csv() {
    let (f, d) = (Fake::new(), tmp("csv"));
    let s = session(&f, &d, "prefer_fresh");
    let r = s
        .fetch(&[fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")], None)
        .unwrap()
        .remove(0);
    r.to_csv(&s.store, &d.join("usd.csv")).unwrap();
    let m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(d.join("usd.manifest.json")).unwrap()).unwrap();
    assert_eq!(m["rows"], 2);
    assert!(
        m["evidence"][0]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://www.bankofcanada.ca/valet/")
    );
    assert_eq!(
        std::fs::read_to_string(d.join("usd.csv"))
            .unwrap()
            .lines()
            .next()
            .unwrap(),
        r#""series","ref_date","value","status""#
    );
}

/// WDS values are requantized exactly and suppression is kept.
#[test]
fn test_quantize() {
    let body = br#"[{"status": "SUCCESS", "object": {"vectorId": 1, "productId": 17100009, "coordinate": "1",
        "vectorDataPoint": [
            {"refPer": "2025-01-01", "value": 4.1435888E7, "decimals": 0, "statusCode": 0, "symbolCode": 0},
            {"refPer": "2025-04-01", "value": 0.30000000000000004, "decimals": 1, "statusCode": 0, "symbolCode": 0},
            {"refPer": "2025-07-01", "value": null, "decimals": 0, "statusCode": 3, "symbolCode": 0}]}}]"#;
    let (rows, _) = wds_parse(body, &s(&["v1"]), "2025-01-01", "2025-12-31").unwrap();
    assert_eq!(
        rows,
        [
            row("v1", "2025-01-01", "41435888"),
            row("v1", "2025-04-01", "0.3"),
            (
                "v1".into(),
                "2025-07-01".into(),
                None,
                Some("statusCode=3".into())
            )
        ]
    );
}

/// Recorded wds fixture parses.
#[test]
fn test_wds() {
    let (rows, meta) = wds_parse(
        &std::fs::read(fix("wds_vector1_latest3.json")).unwrap(),
        &s(&["v1"]),
        "2000-01-01",
        "2100-01-01",
    )
    .unwrap();
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .all(|r| r.2.as_ref().unwrap().bytes().all(|b| b.is_ascii_digit()))
    );
    assert_eq!(meta["v1"]["productId"], 17100009);
}

#[test]
fn test_user_tables() {
    let (f, d) = (Fake::new(), tmp("tables"));
    let s = session(&f, &d, "prefer_fresh");
    let csv = d.join("prices.csv");
    std::fs::write(&csv, "item,cad\na,1.5\nb,2.0\n").unwrap();
    assert!(matches!(
        s.import_table("bad name", &csv),
        Err(Error::Invalid(_))
    ));
    s.import_table("prices", &csv).unwrap();
    let t = s.tables().unwrap();
    assert_eq!(
        (t[0][0].clone(), t[0][1].clone()),
        (json!("prices"), json!(2))
    );
    let c = s.sql().unwrap();
    assert_eq!(
        query(&c, "select sum(cad) from prices").unwrap().1,
        [["3.5"]]
    );
    assert_eq!(
        query(&c, "describe prices")
            .unwrap()
            .1
            .iter()
            .map(|r| r[0].as_str())
            .collect::<Vec<_>>(),
        ["item", "cad"]
    );
    s.drop_table("prices").unwrap();
    assert!(s.tables().unwrap().is_empty());
    assert!(s.store.gc().unwrap() > 0);
}

/// Uncovered interval arithmetic.
#[test]
fn test_uncovered_interval() {
    let d = |x: &str| date(x).unwrap();
    let have = [
        (d("2024-01-03"), d("2024-01-04")),
        (d("2024-01-04"), d("2024-01-06")),
        (d("2024-01-09"), d("2024-01-09")),
    ];
    assert_eq!(
        uncovered(d("2024-01-01"), d("2024-01-10"), &have),
        [
            (d("2024-01-01"), d("2024-01-02")),
            (d("2024-01-07"), d("2024-01-08")),
            (d("2024-01-10"), d("2024-01-10"))
        ]
    );
    assert!(uncovered(d("2024-01-03"), d("2024-01-06"), &have).is_empty());
    assert_eq!(
        uncovered(d("2024-01-03"), d("2024-01-03"), &[]),
        [(d("2024-01-03"), d("2024-01-03"))]
    );
}

/// Malformed source response commits nothing.
#[test]
fn test_malformed() {
    let (f, d) = (Fake::new(), tmp("malformed"));
    f.route("https://www.bankofcanada.ca/valet/observations/", |_| {
        ok_json(&json!({"seriesDetail": {"OTHER": {}}, "observations": []}))
    });
    let s = session(&f, &d, "prefer_fresh");
    let e = s
        .fetch(&[fx(&["FXUSDCAD"], "2024-01-03", "2024-01-04")], None)
        .err()
        .unwrap();
    assert!(e.to_string().contains("returned series"), "{e}");
    assert_eq!(
        s.store.q("select count(*) from partition", []).unwrap()[0][0],
        0
    );
}
