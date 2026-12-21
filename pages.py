"""Assemble the published apps into the gh-pages branch and commit it; `git push origin gh-pages` publishes.

Pages serves the branch root: one folder per app with a title in apps.py, copied from its site/ folder, and an
index linking them. A site/data/manifest.json limits the data to the one generation it names. Run after
`python gate.py`, which builds the rent data.
"""

import json
import shutil
import subprocess
from pathlib import Path

from apps import APPS

R = Path(__file__).resolve().parent
W = R / "target/pages"
PUBLISHED = {k: a for k, a in APPS.items() if a.title}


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

for k in PUBLISHED:
    site = R / "apps" / k / "site"
    m = site / "data/manifest.json"
    # From a data/ folder with a manifest, only the manifest and its generation: no other generation or stage.
    keep = lambda d, n, m=m: [x for x in n if x != m.name] if m.exists() and Path(d) == m.parent else []
    shutil.copytree(site, W / k, ignore=keep)
    if m.exists():
        g = json.loads(m.read_text(encoding="utf-8"))["generation"]
        shutil.copytree(m.parent / "generations" / g, W / k / "data/generations" / g)

items = "\n".join(f'<li><a href="{k}/">{a.title}</a>: {a.about}</li>' for k, a in PUBLISHED.items())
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
