"""The apps in this repository: how the gate checks each one and which are published. Read by gate.py and pages.py.

Each app lives in apps/<key>/. A check runs in that folder and is a command, or a callable taking the folder and
returning an error message (None when it passes). An app with a title is published from its site/ folder; when
site/data/manifest.json exists, only the data generation it names is published with it.
"""

import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

PY = sys.executable
BUILD = ["cargo", "run", "--locked", "--release"]
RENT = [*BUILD, "-p", "renter-cost-burden", "--", "build"]


def migration_rebuild(d: Path) -> str | None:
    """With the cached tables in data/raw (not committed), the build must reproduce site/flows.js."""
    if not (d / "data/raw").is_dir():
        print("gate: migration rebuild skipped, apps/migration/data/raw is absent", flush=True)
        return None
    for s in [[*BUILD, "-p", "migration"], ["git", "diff", "--exit-code", "--", "site/flows.js"]]:
        if subprocess.run(s, cwd=d, check=False).returncode:
            return " ".join(s)
    return None


def rent_deterministic(d: Path) -> str | None:
    """A second rent build reproduces the manifest byte for byte."""
    m = d / "site/data/manifest.json"
    first = m.read_bytes()
    if subprocess.run(RENT, cwd=d, check=False).returncode or m.read_bytes() != first:
        return "a second rent build changed the manifest"
    return None


@dataclass
class App:
    title: str | None
    about: str
    checks: list = field(default_factory=list)


APPS = {
    "library": App(
        None,
        "canada_data, a Python library and command line for free Canadian sources",
        [
            [PY, "-m", "pytest", "-q", "-p", "no:cacheprovider", "--basetemp", "../../target/pytest-tmp", "tests"],
            [PY, "ledger.py", "--check"],
        ],
    ),
    "migration": App(
        "Migration",
        "who moves between the 13 provinces and territories, 2000/01 to 2025/26.",
        [[PY, "tests/check.py"], migration_rebuild],
    ),
    "regions": App(
        "Regional profiles",
        "how a province, region, metro area or community compares with similar places.",
        [
            ["node", "--test", "tests/*.test.js"],  # Node expands the pattern itself
            [*BUILD, "--bin", "neighbours", "--", "site/boundaries"],
            ["git", "diff", "--exit-code", "--", "site/boundaries"],
        ],
    ),
    "rent": App(
        "Renter cost burden",
        "where renters spend 30 % or more of income on shelter.",
        [RENT, rent_deterministic],
    ),
}
