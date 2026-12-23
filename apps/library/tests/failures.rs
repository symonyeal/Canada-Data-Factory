mod common;

use canada_data::{Error, cli, protocols};
use common::{Handler, reply, tmp, transport};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::Ordering::Relaxed};

fn unavailable(r: canada_data::R<impl std::fmt::Debug>, needle: &str) {
    match r {
        Err(Error::Unavailable(m)) => assert!(m.contains(needle), "{m}"),
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

// Retry after 429 then success.
#[test]
fn test_retry_429() {
    let n = Arc::new(Mutex::new(0));
    let m = n.clone();
    let t = transport(
        Handler(Box::new(move |_| {
            *m.lock().unwrap() += 1;
            Ok(if *m.lock().unwrap() < 3 {
                reply(429, b"", &[("retry-after", "1")])
            } else {
                reply(200, b"ok", &[])
            })
        })),
        100 << 20,
    );
    assert_eq!(
        t.get("https://www.bankofcanada.ca/valet/x").unwrap().body,
        b"ok"
    );
    assert_eq!((t.retries.load(Relaxed), t.requests.load(Relaxed)), (2, 3));
}

/// 409 during statcan update exhausts to unavailable.
#[test]
fn test_409_exhausts() {
    let t = transport(Handler(Box::new(|_| Ok(reply(409, b"", &[])))), 100 << 20);
    unavailable(
        t.get("https://www150.statcan.gc.ca/t1/wds/rest/getCubeMetadata"),
        "HTTP 409 after 3 attempts",
    );
}

/// Timeout and certificate failure are unavailable.
#[test]
fn test_timeout_cert() {
    for e in [
        "operation timed out",
        "invalid peer certificate: UnknownIssuer",
    ] {
        let t = transport(Handler(Box::new(move |_| Err(e.to_string()))), 100 << 20);
        unavailable(t.get("https://api.weather.gc.ca/collections"), e);
    }
}

/// Unreviewed host and plain http are refused.
#[test]
fn test_unreviewed_host() {
    let t = transport(Handler(Box::new(|_| Ok(reply(200, b"", &[])))), 100 << 20);
    for url in [
        "https://example.com/x",
        "http://www.bankofcanada.ca/valet/x",
    ] {
        unavailable(t.get(url), "not a reviewed free source");
    }
    assert_eq!(t.requests.load(Relaxed), 0);
}

/// Redirect to unreviewed host is refused.
#[test]
fn test_redirect() {
    let t = transport(
        Handler(Box::new(|_| {
            Ok(reply(
                302,
                b"",
                &[("location", "https://tracker.example.net/x")],
            ))
        })),
        100 << 20,
    );
    unavailable(
        t.get("https://recalls-rappels.canada.ca/en/node/1"),
        "tracker.example.net",
    );
}

/// Byte budget stops transfer.
#[test]
fn test_byte_budget() {
    let t = transport(
        Handler(Box::new(|_| Ok(reply(200, &[b'x'; 5000], &[])))),
        1000,
    );
    unavailable(t.get("https://www.bankofcanada.ca/valet/x"), "budget");
}

/// get(url) returns the url itself, so the parse table drives the walk.
fn walk(
    pages: Vec<(&'static str, Vec<i64>, Option<&'static str>)>,
    cap: usize,
) -> canada_data::R<(Vec<Value>, bool)> {
    let parse = move |doc: &Value, _: &str| {
        let (_, items, next) = pages.iter().find(|p| p.0 == doc.as_str().unwrap()).unwrap();
        Ok((
            items.iter().map(|i| json!(i)).collect(),
            next.map(String::from),
        ))
    };
    protocols::paginate(&mut |u| Ok(json!(u)), "a", &parse, cap)
}

// Paginate detects repeated cursor and duplicate page.
#[test]
fn test_pagination_cycles() {
    let e = walk(
        vec![("a", vec![1, 2], Some("b")), ("b", vec![3], Some("a"))],
        10_000,
    )
    .unwrap_err();
    assert!(e.to_string().contains("repeated cursor"));
    let e = walk(
        vec![
            ("a", vec![1, 2], Some("b")),
            ("b", vec![1, 2], Some("c")),
            ("c", vec![], None),
        ],
        10_000,
    )
    .unwrap_err();
    assert!(e.to_string().contains("duplicate page"));
    let two = || vec![("a", vec![1, 2], Some("b")), ("b", vec![3], None)];
    assert_eq!(
        walk(two(), 10_000).unwrap(),
        (vec![json!(1), json!(2), json!(3)], true)
    );
    assert_eq!(walk(two(), 2).unwrap(), (vec![json!(1), json!(2)], false));
}

/// Arcgis and ckan paging urls.
#[test]
fn test_paging_urls() {
    let p = protocols::arcgis_parse(2);
    let u = protocols::arcgis_url(
        "https://x/arcgis/rest/services/a/FeatureServer/0",
        "1=1",
        0,
        2,
        &[],
    );
    let (_, next) = p(
        &json!({"features": [1, 2], "exceededTransferLimit": true}),
        &u,
    )
    .unwrap();
    let next = next.unwrap();
    assert!(next.contains("resultOffset=2"));
    assert_eq!(p(&json!({"features": [3]}), &next).unwrap().1, None);
    assert!(p(&json!({"error": {"code": 400}}), &u).is_err());
    let u = protocols::ckan_url(
        "ontario",
        "package_search",
        &canada_data::kv(&[("q", "x"), ("rows", "2"), ("start", "0")]),
    )
    .unwrap();
    assert!(u.starts_with("https://data.ontario.ca/api/3/action/package_search?"));
    let parse = protocols::ckan_search_parse(2);
    let doc = json!({"success": true, "result": {"count": 3, "results": [1, 2]}});
    assert!(parse(&doc, &u).unwrap().1.unwrap().contains("start=2"));
    assert!(protocols::ckan_url("atlantis", "package_search", &[]).is_err());
}

fn run(args: &[&str]) -> (i32, String, String) {
    let (mut out, mut err) = (vec![], vec![]);
    let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let code = cli::main(&a, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn test_cli_exit_codes() {
    let home = tmp("cli").join("cli");
    let home = home.to_str().unwrap();
    assert_eq!(
        run(&[
            "--home",
            home,
            "fetch",
            "boc.valet",
            "--series",
            "FXUSDCAD",
            "--from",
            "2024-02-01",
            "--to",
            "2024-01-01"
        ])
        .0,
        2
    );
    let (code, _, err) = run(&[
        "--home",
        home,
        "--policy",
        "offline",
        "fetch",
        "boc.valet",
        "--series",
        "FXUSDCAD",
        "--from",
        "2024-01-03",
        "--to",
        "2024-01-04",
    ]);
    assert_eq!(code, 3);
    assert!(
        err.contains("Incomplete") && err.contains("2024-01-03"),
        "{err}"
    );
    assert_eq!(run(&["--home", home, "replay", "nothing"]).0, 2);
    let (code, out, _) = run(&["search", "taux de change", "--lang", "fr"]);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v[0]["id"], "boc.valet");
    assert!(v[0]["title"].as_str().unwrap().starts_with("Séries Valet"));
}
