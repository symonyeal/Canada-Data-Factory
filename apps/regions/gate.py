"""Local gate, run by the pre-push hook in place of GitHub Actions. Exits non-zero at the first failing step."""
import glob
import subprocess
import sys

PY = sys.executable
MANIFEST = "tools/boundaries/Cargo.toml"
STEPS = [
    ["node", "--test", *sorted(glob.glob("tests/*.test.js"))],
    ["cargo", "fmt", "--check", "--manifest-path", MANIFEST],
    ["cargo", "clippy", "--release", "--all-targets", "--manifest-path", MANIFEST, "--", "-D", "warnings"],
    ["cargo", "test", "--release", "--manifest-path", MANIFEST],
]

for s in STEPS:
    print("gate:", " ".join(s), flush=True)
    if subprocess.run(s, check=False).returncode:
        sys.exit(f"gate failed: {' '.join(s)}")
print("gate passed")
