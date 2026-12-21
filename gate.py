"""Local gate, run by the pre-push hook in place of GitHub Actions. Exits non-zero at the first failing step."""

import glob
import os
import subprocess
import sys
from pathlib import Path

os.chdir(Path(__file__).resolve().parent)
PY = sys.executable
CARGO = ["--workspace", "--locked", "--release"]
RENT = ["cargo", "run", "--locked", "--release", "-p", "renter-cost-burden", "--", "build"]
MANIFEST = "apps/rent/site/data/manifest.json"
STEPS = [
    (".", ["cargo", "fmt", "--all", "--check"]),
    (".", ["cargo", "clippy", *CARGO, "--all-targets", "--", "-D", "warnings"]),
    (".", ["cargo", "test", *CARGO]),
    (".", [PY, "-m", "pytest", "-q", "-p", "no:cacheprovider", "--basetemp", "target/pytest-tmp", "tests"]),
    (".", [PY, "ledger.py", "--check"]),
    ("apps/migration", [PY, "check.py"]),
    ("apps/regions", ["node", "--test", *sorted(glob.glob("tests/*.test.js", root_dir="apps/regions"))]),
    (".", ["cargo", "run", "--locked", "--release", "--bin", "neighbours", "--", "apps/regions/site/boundaries"]),
    (".", ["git", "diff", "--exit-code", "--", "apps/regions/site/boundaries"]),
    ("apps/rent", RENT),
]
# The migration build needs its cached tables (data/raw, not committed); with them it must reproduce flows.js.
if Path("apps/migration/data/raw").is_dir():
    STEPS += [
        ("apps/migration", ["cargo", "run", "--locked", "--release", "-p", "migration"]),
        (".", ["git", "diff", "--exit-code", "--", "apps/migration/flows.js"]),
    ]
else:
    print("gate: migration rebuild skipped, apps/migration/data/raw is absent", flush=True)

for cwd, s in STEPS:
    print("gate:", cwd, " ".join(s[:10]), flush=True)
    if subprocess.run(s, cwd=cwd, check=False).returncode:
        sys.exit(f"gate failed: {' '.join(s)}")
# The rent build is deterministic: a second run reproduces the manifest byte for byte.
first = Path(MANIFEST).read_bytes()
if subprocess.run(RENT, cwd="apps/rent", check=False).returncode or Path(MANIFEST).read_bytes() != first:
    sys.exit("gate failed: a second rent build changed the manifest")
print("gate passed")
