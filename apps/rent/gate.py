"""Local gate, run by the pre-push hook in place of GitHub Actions. Exits non-zero at the first failing step."""
import subprocess
import sys

PY = sys.executable
BUILD = ["cargo", "run", "--release", "--locked", "--", "build"]
COPY = (
    "import shutil; "
    "shutil.copyfile('site/data/manifest.json', 'target/manifest-baseline.json')"
)
CMP = (
    "import filecmp, sys; "
    "sys.exit(0 if filecmp.cmp('target/manifest-baseline.json', 'site/data/manifest.json', shallow=False) else 1)"
)
STEPS = [
    ["cargo", "fmt", "--check"],
    ["cargo", "clippy", "--locked", "--all-targets", "--", "-D", "warnings"],
    ["cargo", "test", "--locked"],
    BUILD,
    [PY, "-c", COPY],
    BUILD,
    [PY, "-c", CMP],
]

for s in STEPS:
    print("gate:", " ".join(s), flush=True)
    if subprocess.run(s, check=False).returncode:
        sys.exit(f"gate failed: {' '.join(s)}")
print("gate passed")
