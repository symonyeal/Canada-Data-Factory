"""Sparse live probe of every adapter family through the CLI, using a throwaway store under data/.

Prints one line per check: PASS/FAIL, the exit code, the wall time and a short summary. Not part of the timed
benchmarks; run it to confirm the sources still answer from this network.
"""
import json
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).parent
HOME = ROOT / "data" / "live-check"
shutil.rmtree(HOME, ignore_errors=True)


def canada(*args, policy="prefer_fresh"):
    t = time.perf_counter()
    p = subprocess.run([sys.executable, "-m", "canada_data.cli", "--home", str(HOME), "--policy", policy, *args],
                       cwd=ROOT, capture_output=True, text=True, encoding="utf-8")
    return p.returncode, p.stdout, p.stderr, time.perf_counter() - t


CHECKS = [
    ("valet cold, four cells", ["fetch", "boc.valet", "--series", "FXUSDCAD,FXEURCAD", "--from", "2024-01-03",
                                "--to", "2024-01-04", "--pin", "january-rates"],
     lambda o, e: "FXUSDCAD,2024-01-03,1.3356" in o and "FXEURCAD,2024-01-03,1.4577" in o and "1 remote request" in e),
    ("valet warm, new process", ["fetch", "boc.valet", "--series", "FXEURCAD,FXUSDCAD", "--from", "2024-01-03",
                                 "--to", "2024-01-04"], lambda o, e: "0 remote request" in e and o.count("\n") == 5),
    ("replay offline", ["replay", "january-rates"], lambda o, e: o.count("\n") == 5, "offline"),
    ("offline miss", ["fetch", "boc.valet", "--series", "FXGBPCAD", "--from", "2024-01-03", "--to", "2024-01-04"],
     lambda o, e: "Incomplete" in e, "offline", 3),
    ("statcan vectors", ["fetch", "statcan.vector", "--series", "v1,v2", "--from", "2025-01-01", "--to", "2025-12-31"],
     lambda o, e: "v1,2025-07-01," in o and "v2,2025-07-01," in o),
    ("recall trace", ["trace", "recall:RA-81816"],
     lambda o, e: "lot=lot:02510375/XQ3025001A" in o and "lot=lot:02510375/XQ3025004A" in o and "dpd:99960" in o),
    ("wds cube metadata", ["call", "wds", "getCubeMetadata", "json=[{\"productId\":17100009}]"],
     lambda o, e: '"productId": "17100009"' in o or '"productId": 17100009' in o),
    ("valet groups", ["call", "valet", "lists/groups"], lambda o, e: "FX_RATES_DAILY" in o),
    ("dpd ingredient", ["call", "dpd", "activeingredient", "id=99960"], lambda o, e: "CANAGLIFLOZIN" in o),
    ("cnf nutrients", ["call", "cnf", "nutrientamount", "id=2314"], lambda o, e: "nutrient_value" in o),
    ("ckan federal", ["call", "ckan", "package_search", "q=interprovincial migration", "rows=2"],
     lambda o, e: '"count"' in o),
    ("ckan ontario", ["call", "ckan", "package_search", "q=population", "rows=1", "--portal", "ontario"],
     lambda o, e: '"count"' in o),
    ("ckan alberta", ["call", "ckan", "organization_list", "--portal", "alberta"], lambda o, e: o.startswith("[")),
    ("ckan bc", ["call", "ckan", "package_search", "q=wildfire", "rows=1", "--portal", "bc"], lambda o, e: '"count"' in o),
    ("ckan quebec", ["call", "ckan", "package_search", "q=population", "rows=1", "--portal", "quebec"],
     lambda o, e: '"count"' in o),
    ("ckan toronto", ["call", "ckan", "package_search", "q=ttc", "rows=1", "--portal", "toronto"],
     lambda o, e: '"count"' in o),
    ("geomet climate-daily paged", ["call", "geomet", "climate-daily", "CLIMATE_IDENTIFIER=2101300",
                                    "--cap", "15", "limit=5"], lambda o, e: len(json.loads(o)) == 15),
    ("openparliament votes", ["call", "parl", "votes", "--cap", "3", "limit=2"], lambda o, e: len(json.loads(o)) == 3),
    ("nova scotia socrata", ["call", "socrata", "usky-cwe7", "--cap", "3"], lambda o, e: len(json.loads(o)) >= 1),
    ("socrata non-tabular refused", ["call", "socrata", "t7rf-pa6d", "--cap", "3"], lambda o, e: "403" in e, "prefer_fresh", 4),
    ("bc wfs", ["call", "wfs", "pub:WHSE_LAND_AND_NATURAL_RESOURCE.PROT_CURRENT_FIRE_PNTS_SP", "--cap", "3"],
     lambda o, e: len(json.loads(o)) >= 1),
    ("recall export filter", ["call", "recalls", "export", "Category=Drugs", "Title=canagliflozin"],
     lambda o, e: '"81816"' in o),
]

fails = 0
for check in CHECKS:
    name, args, ok = check[:3]
    policy = check[3] if len(check) > 3 else "prefer_fresh"
    want = check[4] if len(check) > 4 else 0
    code, out, err, dt = canada(*args, policy=policy)
    good = code == want and ok(out, err)
    fails += not good
    print(f"{'PASS' if good else 'FAIL'} {name:30s} exit={code} {dt:5.2f}s  {(err.strip().splitlines() or [''])[-1][:90]}")
    if not good:
        print("   stdout:", out[:300].replace("\n", " | "))
sys.exit(1 if fails else 0)
