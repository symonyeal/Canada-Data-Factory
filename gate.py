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
data = json.loads((root / "flows.js").read_text().split("=", 1)[1].strip(";\n"))
assert len(data["years"]) == 26 and len(data["names"]) == 13
for year in range(2000, 2026):
    m = data["years"][str(year)]
    assert len(m) == 13 and all(len(row) == 13 for row in m)
    for i, row in enumerate(m):
        for j, n in enumerate(row):
            assert n is None if i == j else type(n) is int and n >= 0
errors = []
with sync_playwright() as pw:
    browser = pw.chromium.launch(channel="chrome", headless=True)
    page = browser.new_page(viewport={"width": 1350, "height": 900}, offline=True)
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto((root / "index.html").resolve().as_uri())
    assert page.locator("#network g").count() == 13
    assert page.locator("#network path").count() == 12
    assert page.locator("#all tr").count() == 14
    for y in range(2000, 2026):
        page.locator("#year").fill(str(y))
        m = data["years"][str(y)]
        for i in (4, 7):
            arrivals = sum(row[i] for row in m if row[i] is not None)
            departures = sum(n for n in m[i] if n is not None)
            target = [arrivals, departures, arrivals - departures]
            cells = page.locator("#metrics td:nth-child(%s)" % (2 if i == 4 else 3))
            assert [int(t.replace(",", "")) for t in cells.all_text_contents()] == target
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
print("Offline preview passed for 26 periods, two focus regions, controls, export and viewport widths.")
