from pathlib import Path
import json
import subprocess
import sys
from playwright.sync_api import sync_playwright

root = Path(__file__).parent
tmp = root / "data" / "pytest-tmp"
if subprocess.run([sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", "--basetemp", str(tmp), "tests"],
                  cwd=root).returncode:
    sys.exit("unit tests failed")
if subprocess.run([sys.executable, "ledger.py", "--check"], cwd=root).returncode:
    sys.exit("ledger out of step with the DESIGN.md inventory")
data = json.loads((root / "flows.js").read_text().split("=", 1)[1].strip(";\n"))
assert len(data["years"]) == 26 and len(data["names"]) == 13
for year in range(2000, 2026):
    m = data["years"][str(year)]
    assert len(m) == 13 and all(len(row) == 13 for row in m)
    for i, row in enumerate(m):
        for j, n in enumerate(row):
            assert n is None if i == j else type(n) is int and n >= 0
    assert len(data["population"][str(year)]) == 13 and all(p > 10_000 for p in data["population"][str(year)])
sys.path.insert(0, str(root))
from canada_data import analytics as A  # noqa: E402


def fixed(x, d=1):
    """atlas.js fixed(): sign on positives, none on zero."""
    s = f"{x:,.{d}f}"
    return "+" + s if x > 0 else s


def rnd(x):
    """atlas.js rnd(): half away from zero."""
    return int((abs(x) + 0.5) // 1) * (1 if x >= 0 else -1)


def cells(page, table, col):
    return page.locator(f"#{table} tr td:nth-child({col})").all_text_contents()


errors = []
with sync_playwright() as pw:
    browser = pw.chromium.launch(channel="chrome", headless=True)
    page = browser.new_page(viewport={"width": 1350, "height": 900}, offline=True)
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto((root / "index.html").resolve().as_uri())
    assert page.locator("#network g").count() == 13
    assert page.locator("#network path").count() == 12
    assert page.locator("#all tr").count() == 14
    base = data["years"]["2015"]
    for y in range(2000, 2026):
        page.locator("#year").fill(str(y))
        m, pop = data["years"][str(y)], data["population"][str(y)]
        rk = A.ranks([A.rate(m, pop, i) for i in range(13)])
        for i in (4, 7):
            col = cells(page, "metrics", 2 if i == 4 else 3)
            assert [int(t.replace(",", "")) for t in col[:3]] == [A.arr(m, i), A.dep(m, i), A.net(m, i)]
            assert col[3] == fixed(A.rate(m, pop, i)) and col[4] == str(rk[i]), (y, i, col)
            ch = cells(page, "changes", 2 if i == 4 else 4)
            assert ch == [fixed(f(m, i) - f(base, i), 0) for f in (A.arr, A.dep, A.net)], (y, i, ch)
        med = A.compare(m, pop, 4, 7)["median_rate"]
        assert fixed(med) + " per 1,000" in page.locator("#median").inner_text()
        c = A.contributions(m, base, 4)
        assert sum(c.values()) == A.net(m, 4) - A.net(base, 4)
        note = page.locator("#contribNote").inner_text()
        assert "(reconciled)" in note and fixed(sum(c.values()), 0) in note, note
        bars = sorted(t.split(": ")[1] for t in page.locator("#contrib g title").all_text_contents())
        assert bars == sorted(fixed(v, 0) for v in c.values())
    # reversed peers negate the gap
    gap = cells(page, "metrics", 4)[:3]
    page.select_option("#region", "Ontario")
    page.select_option("#peer", "Alberta")
    assert [int(g.replace(",", "")) for g in cells(page, "metrics", 4)[:3]] == [-int(g.replace(",", "")) for g in gap]
    page.select_option("#region", "Alberta")
    page.select_option("#peer", "Ontario")
    # scenario lab against the accounting model
    m = data["years"]["2025"]
    for kind in ("focus_to_peer", "peer_to_focus", "focus_departures", "focus_arrivals"):
        page.select_option("#routes", kind)
        page.locator("#share").fill("50")
        h = A.scenario(m, A.route_set(kind, 4, 7, 13), 0.5)
        lab = [[int(x.replace(",", "")) for x in r] for r in
               [page.locator(f"#lab tr:nth-child({k}) td").all_text_contents() for k in (2, 3, 4, 5)]]
        assert lab[0] == [A.net(m, 4), rnd(A.net(h, 4)), rnd(A.net(h, 4) - A.net(m, 4))], (kind, lab)
        assert lab[1] == [A.net(m, 7), rnd(A.net(h, 7)), rnd(A.net(h, 7) - A.net(m, 7))], (kind, lab)
        assert lab[2] == [0, 0, 0]
        removed = sum(m[o][d] for o, d in A.route_set(kind, 4, 7, 13)) * 0.5
        assert lab[3][2] == rnd(-removed)
    with page.expect_download() as sc:
        page.click("#labExport")
    rows = sc.value.path().read_text().splitlines()
    assert len(rows) == 5 and all(",Hypothetical,Scenario lab" in r for r in rows[1:])
    # zero baseline gives an undefined percentage, not infinity
    page.evaluate("atlas.years[2015].forEach(r=>{if(r[4]!==null)r[4]=0});render()")
    assert cells(page, "changes", 3)[0] == "n/a"
    page.reload()
    page.locator("#network g").first.click()
    assert "Yukon" in page.locator("h1").inner_text()
    page.select_option("#direction", "Departures")
    assert "from Yukon" in page.locator("h1").inner_text()
    page.select_option("#peer", "Yukon")
    assert page.input_value("#peer") != page.input_value("#region")
    page.click("#play")
    page.click("#play")
    with page.expect_download() as dl:
        page.click("#download")
    exported = dl.value.path().read_text().splitlines()
    assert len(exported) == 14 and all(",Final," in r for r in exported[1:])
    page.locator("#year").fill("2025")
    with page.expect_download() as latest:
        page.click("#download")
    rows = latest.value.path().read_text().splitlines()
    assert len(rows) == 14 and all(",Preliminary,Statistics Canada" in r for r in rows[1:])
    page.select_option("#region", "Alberta")
    page.evaluate("atlas.years[2025][4][7]=0;render()")
    assert page.locator("#network path").count() == sum(
        bool(n) for j, n in enumerate(data["years"]["2025"][4]) if j != 7)
    for width in (1350, 390):
        page.set_viewport_size({"width": width, "height": 900})
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    assert not errors, errors
    browser.close()
print("Offline preview passed for 26 periods: counts, rates, ranks, baseline changes, reconciled contributions, "
      "reversed peers, four scenario selections, exports and viewport widths.")
