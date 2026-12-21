//! Sparse live probe of every adapter family through the `canada` binary, using a throwaway store.
//!
//! Needs the network, so it is ignored by default:
//!     cargo test --release -p canada-data --test live -- --ignored --nocapture
//! Prints one line per check: PASS/FAIL, the exit code, the wall time and the last diagnostic line.
use std::{process::Command, time::Instant};

type Ok = fn(&str, &str) -> bool;

fn len(o: &str) -> usize {
    serde_json::from_str::<serde_json::Value>(o)
        .ok()
        .and_then(|v| v.as_array().map(Vec::len))
        .unwrap_or(0)
}

/// (name, args, policy, exit code, check on stdout and stderr).
const CHECKS: [(&str, &[&str], &str, i32, Ok); 22] = [
    (
        "valet cold, four cells",
        &[
            "fetch",
            "boc.valet",
            "--series",
            "FXUSDCAD,FXEURCAD",
            "--from",
            "2024-01-03",
            "--to",
            "2024-01-04",
            "--pin",
            "january-rates",
        ],
        "prefer_fresh",
        0,
        |o, e| {
            o.contains("FXUSDCAD,2024-01-03,1.3356")
                && o.contains("FXEURCAD,2024-01-03,1.4577")
                && e.contains("1 remote request")
        },
    ),
    (
        "valet warm, new process",
        &[
            "fetch",
            "boc.valet",
            "--series",
            "FXEURCAD,FXUSDCAD",
            "--from",
            "2024-01-03",
            "--to",
            "2024-01-04",
        ],
        "prefer_fresh",
        0,
        |o, e| e.contains("0 remote request") && o.matches('\n').count() == 5,
    ),
    (
        "replay offline",
        &["replay", "january-rates"],
        "offline",
        0,
        |o, _| o.matches('\n').count() == 5,
    ),
    (
        "offline miss",
        &[
            "fetch",
            "boc.valet",
            "--series",
            "FXGBPCAD",
            "--from",
            "2024-01-03",
            "--to",
            "2024-01-04",
        ],
        "offline",
        3,
        |_, e| e.contains("Incomplete"),
    ),
    (
        "statcan vectors",
        &[
            "fetch",
            "statcan.vector",
            "--series",
            "v1,v2",
            "--from",
            "2025-01-01",
            "--to",
            "2025-12-31",
        ],
        "prefer_fresh",
        0,
        |o, _| o.contains("v1,2025-07-01,") && o.contains("v2,2025-07-01,"),
    ),
    (
        "recall trace",
        &["trace", "recall:RA-81816"],
        "prefer_fresh",
        0,
        |o, _| {
            o.contains("lot=lot:02510375/XQ3025001A")
                && o.contains("lot=lot:02510375/XQ3025004A")
                && o.contains("dpd:99960")
        },
    ),
    (
        "wds cube metadata",
        &[
            "call",
            "wds",
            "getCubeMetadata",
            "json=[{\"productId\":17100009}]",
        ],
        "prefer_fresh",
        0,
        |o, _| o.contains("\"productId\": \"17100009\"") || o.contains("\"productId\": 17100009"),
    ),
    (
        "valet groups",
        &["call", "valet", "lists/groups"],
        "prefer_fresh",
        0,
        |o, _| o.contains("FX_RATES_DAILY"),
    ),
    (
        "dpd ingredient",
        &["call", "dpd", "activeingredient", "id=99960"],
        "prefer_fresh",
        0,
        |o, _| o.contains("CANAGLIFLOZIN"),
    ),
    (
        "cnf nutrients",
        &["call", "cnf", "nutrientamount", "id=2314"],
        "prefer_fresh",
        0,
        |o, _| o.contains("nutrient_value"),
    ),
    (
        "ckan federal",
        &[
            "call",
            "ckan",
            "package_search",
            "q=interprovincial migration",
            "rows=2",
        ],
        "prefer_fresh",
        0,
        |o, _| o.contains("\"count\""),
    ),
    (
        "ckan ontario",
        &[
            "call",
            "ckan",
            "package_search",
            "q=population",
            "rows=1",
            "--portal",
            "ontario",
        ],
        "prefer_fresh",
        0,
        |o, _| o.contains("\"count\""),
    ),
    (
        "ckan alberta",
        &["call", "ckan", "organization_list", "--portal", "alberta"],
        "prefer_fresh",
        0,
        |o, _| o.starts_with('['),
    ),
    (
        "ckan bc",
        &[
            "call",
            "ckan",
            "package_search",
            "q=wildfire",
            "rows=1",
            "--portal",
            "bc",
        ],
        "prefer_fresh",
        0,
        |o, _| o.contains("\"count\""),
    ),
    (
        "ckan quebec",
        &[
            "call",
            "ckan",
            "package_search",
            "q=population",
            "rows=1",
            "--portal",
            "quebec",
        ],
        "prefer_fresh",
        0,
        |o, _| o.contains("\"count\""),
    ),
    (
        "ckan toronto",
        &[
            "call",
            "ckan",
            "package_search",
            "q=ttc",
            "rows=1",
            "--portal",
            "toronto",
        ],
        "prefer_fresh",
        0,
        |o, _| o.contains("\"count\""),
    ),
    (
        "geomet climate-daily paged",
        &[
            "call",
            "geomet",
            "climate-daily",
            "CLIMATE_IDENTIFIER=2101300",
            "--cap",
            "15",
            "limit=5",
        ],
        "prefer_fresh",
        0,
        |o, _| len(o) == 15,
    ),
    (
        "openparliament votes",
        &["call", "parl", "votes", "--cap", "3", "limit=2"],
        "prefer_fresh",
        0,
        |o, _| len(o) == 3,
    ),
    (
        "nova scotia socrata",
        &["call", "socrata", "usky-cwe7", "--cap", "3"],
        "prefer_fresh",
        0,
        |o, _| len(o) >= 1,
    ),
    (
        "socrata non-tabular refused",
        &["call", "socrata", "t7rf-pa6d", "--cap", "3"],
        "prefer_fresh",
        4,
        |_, e| e.contains("403"),
    ),
    (
        "bc wfs",
        &[
            "call",
            "wfs",
            "pub:WHSE_LAND_AND_NATURAL_RESOURCE.PROT_CURRENT_FIRE_PNTS_SP",
            "--cap",
            "3",
        ],
        "prefer_fresh",
        0,
        |o, _| len(o) >= 1,
    ),
    (
        "recall export filter",
        &[
            "call",
            "recalls",
            "export",
            "Category=Drugs",
            "Title=canagliflozin",
        ],
        "prefer_fresh",
        0,
        |o, _| o.contains("\"81816\""),
    ),
];

#[test]
#[ignore = "needs the network"]
fn live() {
    let home = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("live-check");
    let _ = std::fs::remove_dir_all(&home);
    let mut fails = 0;
    for (name, args, policy, want, ok) in CHECKS {
        let t = Instant::now();
        let p = Command::new(env!("CARGO_BIN_EXE_canada"))
            .arg("--home")
            .arg(&home)
            .args(["--policy", policy])
            .args(args)
            .output()
            .unwrap();
        let (o, e) = (
            String::from_utf8_lossy(&p.stdout),
            String::from_utf8_lossy(&p.stderr),
        );
        let code = p.status.code().unwrap_or(-1);
        let good = code == want && ok(&o, &e);
        fails += usize::from(!good);
        let last: String = e
            .trim()
            .lines()
            .last()
            .unwrap_or("")
            .chars()
            .take(90)
            .collect();
        println!(
            "{} {name:30} exit={code} {:5.2}s  {last}",
            if good { "PASS" } else { "FAIL" },
            t.elapsed().as_secs_f64()
        );
        if !good {
            println!(
                "   stdout: {}",
                o.chars().take(300).collect::<String>().replace('\n', " | ")
            );
        }
    }
    assert_eq!(fails, 0, "{fails} live check(s) failed");
}
