"""Rebuild the offline matrix from a free Statistics Canada bulk download."""
import csv
import hashlib
import io
import json
from pathlib import Path
from urllib.request import Request, urlopen
from zipfile import ZipFile

URL = "https://www150.statcan.gc.ca/n1/tbl/csv/17100022-eng.zip"
NAMES = ("Yukon", "Northwest Territories", "Nunavut", "British Columbia",
         "Alberta", "Saskatchewan", "Manitoba", "Ontario", "Quebec",
         "New Brunswick", "Prince Edward Island", "Nova Scotia", "Newfoundland and Labrador")
OUT = Path(__file__).with_name("flows.js")


def extract(raw):
    years = {}
    with ZipFile(io.BytesIO(raw)) as archive:
        if archive.getinfo("17100022.csv").file_size > 10_000_000:
            raise ValueError("Unexpected table size")
        notes = archive.read("17100022_MetaData.csv").decode("utf-8-sig")
        if "final up to 2024/2025 and preliminary for 2025/2026" not in notes:
            raise ValueError("Review release notes before updating the displayed period")
        table = archive.read("17100022.csv").decode("utf-8-sig")
    for row in csv.DictReader(io.StringIO(table)):
        year = int(row["REF_DATE"][:4])
        if year < 2000:
            continue
        if (row["REF_DATE"] != f"{year}/{year+1}" or row["STATUS"] or
                row["SCALAR_FACTOR"] != "units" or row["UOM"] != "Persons"):
            raise ValueError("Unsupported period, status or units")
        i = NAMES.index(row["GEO"].removesuffix(", province of origin"))
        j = NAMES.index(row["Geography, province of destination"].removesuffix(", province of destination"))
        matrix = years.setdefault(year, [[None] * 13 for _ in NAMES])
        if i == j or matrix[i][j] is not None or not row["VALUE"].isdigit():
            raise ValueError("Invalid or duplicate route")
        matrix[i][j] = int(row["VALUE"])
    if sorted(years) != list(range(2000, 2026)):
        raise ValueError("Review reporting periods")
    for matrix in years.values():
        if sum(x is not None for row in matrix for x in row) != 156:
            raise ValueError("Missing route")
    return dict(names=NAMES, years=years, sha256=hashlib.sha256(raw).hexdigest())


if __name__ == "__main__":
    with urlopen(Request(URL, headers={"User-Agent": "CanadaAtlas/0.1 public data download"}), timeout=30) as response:
        data = extract(response.read(5_000_000))
    staging = OUT.with_suffix(".part")
    staging.write_text("const atlas=" + json.dumps(data, separators=(",", ":")) + ";\n", encoding="utf-8")
    staging.replace(OUT)
    print(OUT.stat().st_size, "bytes", data["sha256"])
