"""Offline browser check of the migration dashboard against the measures in flows.js (computed by src/main.rs).

Contributions and the scenario lab depend on the selection, so the page computes them; they are checked here
against their accounting identities: contributions sum to the change in net migration, and national net stays zero.
"""
from pathlib import Path
import json
from playwright.sync_api import sync_playwright

root = Path(__file__).resolve().parents[1] / "site"
data = json.loads((root / "flows.js").read_text(encoding="utf-8").split("=", 1)[1].strip(";\n"))
Q = data["measures"]
assert len(data["years"]) == 26 and len(data["names"]) == 13
for year in range(2000, 2026):
    m = data["years"][str(year)]
    assert len(m) == 13 and all(len(row) == 13 for row in m)
    for i, row in enumerate(m):
        for j, n in enumerate(row):
            assert n is None if i == j else type(n) is int and n >= 0
    assert len(data["population"][str(year)]) == 13 and all(p > 10_000 for p in data["population"][str(year)])
    assert sum(Q[str(year)]["net"]) == 0


def fixed(x, d=1):
    """atlas.js fixed(): sign on positives, none on zero."""
    s = f"{x:,.{d}f}"
    return "+" + s if x > 0 else s


def rnd(x):
    """atlas.js rnd(): half away from zero."""
    return int((abs(x) + 0.5) // 1) * (1 if x >= 0 else -1)


def cells(page, table, col):
    return page.locator(f"#{table} tr td:nth-child({col})").all_text_contents()


ROUTES = {"focus_to_peer": lambda a, b: [(a, b)], "peer_to_focus": lambda a, b: [(b, a)],
          "focus_departures": lambda a, b: [(a, j) for j in range(13) if j != a],
          "focus_arrivals": lambda a, b: [(i, a) for i in range(13) if i != a]}

errors = []
with sync_playwright() as pw:
    browser = pw.chromium.launch(channel="msedge", headless=True)
    page = browser.new_page(viewport={"width": 1350, "height": 900}, offline=True)
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto((root / "index.html").resolve().as_uri())
    assert page.locator("#network g").count() == 13
    assert page.locator("#network path").count() == 12
    assert page.locator("#all tr").count() == 14
    base, qb = data["years"]["2015"], Q["2015"]
    for y in range(2000, 2026):
        page.locator("#year").fill(str(y))
        m, q = data["years"][str(y)], Q[str(y)]
        for i in (4, 7):
            col = cells(page, "metrics", 2 if i == 4 else 3)
            assert [int(t.replace(",", "")) for t in col[:3]] == [q["arr"][i], q["dep"][i], q["net"][i]]
            assert col[3] == fixed(q["rate"][i]) and col[4] == str(q["rank"][i]), (y, i, col)
            ch = cells(page, "changes", 2 if i == 4 else 4)
            assert ch == [fixed(q[k][i] - qb[k][i], 0) for k in ("arr", "dep", "net")], (y, i, ch)
        assert fixed(q["median"]) + " per 1,000" in page.locator("#median").inner_text()
        delta = q["net"][4] - qb["net"][4]
        note = page.locator("#contribNote").inner_text()
        assert "(reconciled)" in note and fixed(delta, 0) in note, note
        bars = sorted(t.split(": ")[1] for t in page.locator("#contrib g title").all_text_contents())
        c = [(m[j][4] - m[4][j]) - (base[j][4] - base[4][j]) for j in range(13) if j != 4]
        assert bars == sorted(fixed(v, 0) for v in c)
    # reversed peers negate the gap
    gap = cells(page, "metrics", 4)[:3]
    page.select_option("#region", "Ontario")
    page.select_option("#peer", "Alberta")
    assert [int(g.replace(",", "")) for g in cells(page, "metrics", 4)[:3]] == [-int(g.replace(",", "")) for g in gap]
    page.select_option("#region", "Alberta")
    page.select_option("#peer", "Ontario")
    # scenario lab: cutting a share f of a route lowers its destination's net and raises its origin's by f times it
    m, q = data["years"]["2025"], Q["2025"]
    for kind, sel in ROUTES.items():
        page.select_option("#routes", kind)
        page.locator("#share").fill("50")
        lab = [[int(x.replace(",", "")) for x in r] for r in
               [page.locator(f"#lab tr:nth-child({k}) td").all_text_contents() for k in (2, 3, 4, 5)]]
        for row, a in zip(lab[:2], (4, 7)):
            d = 0.5 * sum(m[o][t] * ((o == a) - (t == a)) for o, t in sel(4, 7))
            assert row == [q["net"][a], rnd(q["net"][a] + d), rnd(d)], (kind, a, row)
        assert lab[2] == [0, 0, 0]
        assert lab[3][2] == rnd(-0.5 * sum(m[o][t] for o, t in sel(4, 7)))
    with page.expect_download() as sc:
        page.click("#labExport")
    rows = sc.value.path().read_text().splitlines()
    assert len(rows) == 5 and all(",Hypothetical,Scenario lab" in r for r in rows[1:])
    # zero baseline gives an undefined percentage, not infinity
    page.evaluate("atlas.measures[2015].arr[4]=0;render()")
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
print("Migration dashboard passed for 26 periods: measures, ranks, baseline changes, reconciled contributions, "
      "reversed peers, four scenario selections, exports and viewport widths.")
