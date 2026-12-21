"""Local gate, run by the pre-push hook in place of GitHub Actions. Exits non-zero at the first failing step:
the Rust workspace, then each app's checks as apps.py lists them."""

import os
import subprocess
import sys
from pathlib import Path

from apps import APPS

R = Path(__file__).resolve().parent
os.chdir(R)
CARGO = ["--workspace", "--locked", "--release"]
WORKSPACE = [
    ["cargo", "fmt", "--all", "--check"],
    ["cargo", "clippy", *CARGO, "--all-targets", "--", "-D", "warnings"],
    ["cargo", "test", *CARGO],
]

for s in WORKSPACE:
    print("gate:", " ".join(s), flush=True)
    if subprocess.run(s, check=False).returncode:
        sys.exit(f"gate failed: {' '.join(s)}")
for k, a in APPS.items():
    d = R / "apps" / k
    for c in a.checks:
        print(f"gate: apps/{k}", " ".join(c[:10]) if isinstance(c, list) else c.__name__, flush=True)
        e = (" ".join(c) if subprocess.run(c, cwd=d, check=False).returncode else None) if isinstance(c, list) else c(d)
        if e:
            sys.exit(f"gate failed: apps/{k}: {e}")
print("gate passed")
