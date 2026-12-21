"""Assemble the three apps into the gh-pages branch and commit it; `git push origin gh-pages` publishes.

Pages serves the branch root: migration/, regions/ and rent/ (the rent site with its manifest and the one
generation it names), and an index linking them. Run after `python gate.py`, which builds the rent data.
"""

import json
import shutil
import subprocess
from pathlib import Path

R = Path(__file__).resolve().parent
W = R / "target/pages"
APPS = {
    "migration": ("Migration", "who moves between the 13 provinces and territories, 2000/01 to 2025/26."),
    "regions": ("Regional profiles", "how a province, region, metro area or community compares with similar places."),
    "rent": ("Renter cost burden", "where renters spend 30 % or more of income on shelter."),
}


def git(*a, cwd=R):
    return subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True, text=True).stdout


if not (W / ".git").exists():
    shutil.rmtree(W, ignore_errors=True)
    git("worktree", "prune")
    if git("ls-remote", "--heads", "origin", "gh-pages"):
        git("fetch", "origin", "gh-pages:gh-pages")
        git("worktree", "add", str(W), "gh-pages")
    else:
        git("worktree", "add", "--orphan", "-b", "gh-pages", str(W))
for p in W.iterdir():
    if p.name != ".git":
        shutil.rmtree(p) if p.is_dir() else p.unlink()

m = W / "migration"
m.mkdir()
for f in ["index.html", "atlas.js", "atlas.css", "flows.js"]:
    shutil.copy2(R / "apps/migration" / f, m / f)
shutil.copytree(R / "apps/regions/site", W / "regions")
rent = R / "apps/rent/site"
shutil.copytree(rent, W / "rent", ignore=lambda d, _: ["data"] if Path(d) == rent else [])
g = json.loads((rent / "data/manifest.json").read_text(encoding="utf-8"))["generation"]
(W / "rent/data").mkdir()
shutil.copy2(rent / "data/manifest.json", W / "rent/data/manifest.json")
shutil.copytree(rent / "data/generations" / g, W / "rent/data/generations" / g)

items = "\n".join(f'<li><a href="{k}/">{t}</a>: {d}</li>' for k, (t, d) in APPS.items())
(W / "index.html").write_text(
    f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Canada Data Factory</title>
<style>body{{font:16px/1.5 system-ui,sans-serif;max-width:40rem;margin:3rem auto;padding:0 1rem}}</style></head>
<body><h1>Canada Data Factory</h1>
<p>Three dashboards about Canadian places, built from free public data.
<a href="https://github.com/symonyeal/Canada-Data-Factory">Source code</a>.</p>
<ul>
{items}
</ul></body></html>
""",
    encoding="utf-8",
    newline="\n",
)
(W / ".nojekyll").write_text("")

git("add", "-A", cwd=W)
if git("status", "--porcelain", cwd=W):
    git("commit", "-q", "-m", f"Publish from main {git('rev-parse', '--short', 'HEAD').strip()}", cwd=W)
    print("gh-pages committed; push with: git push origin gh-pages")
else:
    print("gh-pages unchanged")
