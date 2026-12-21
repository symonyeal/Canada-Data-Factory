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


POP_TABLE = 17100009  # Population estimates, quarterly; members 1-15 are Canada, provinces and territories
POP_MEMBERS = {12: "Yukon", 14: "Northwest Territories", 15: "Nunavut", 11: "British Columbia", 10: "Alberta",
               9: "Saskatchewan", 8: "Manitoba", 7: "Ontario", 6: "Quebec", 5: "New Brunswick",
               3: "Prince Edward Island", 4: "Nova Scotia", 2: "Newfoundland and Labrador"}


def population(years):
    """July 1 population for each region and migration year, in NAMES order, through canada_data.

    A migration year y/y+1 runs from July 1 of y, so its denominator is the July 1, y estimate.
    """
    from canada_data import Session, Vectors
    with Session(Path(__file__).with_name("data") / "refresh") as ca:
        meta = ca.call("statcan.cube", "https://www150.statcan.gc.ca/t1/wds/rest/getCubeMetadata",
                       payload=[{"productId": POP_TABLE}])[0]["object"]
        geo = {m["memberId"]: m["memberNameEn"] for m in meta["dimension"][0]["member"]}
        if any(geo[k] != v for k, v in POP_MEMBERS.items()):
            raise ValueError("Review population table members")
        info = ca.call("statcan.cube", "https://www150.statcan.gc.ca/t1/wds/rest/getSeriesInfoFromCubePidCoord",
                       payload=[{"productId": POP_TABLE, "coordinate": f"{k}.0.0.0.0.0.0.0.0.0"} for k in POP_MEMBERS])
        vec = {int(x["object"]["coordinate"].split(".")[0]): x["object"]["vectorId"] for x in info}
        res = ca.fetch(Vectors([vec[k] for k in POP_MEMBERS], f"{min(years)}-07-01", f"{max(years)}-07-01"))
        got = {(r[0], r[1]): r[2] for r in res.rows()}
        evidence = res.evidence()
    out = {}
    for y in years:
        row = [got.get((f"v{vec[k]}", f"{y}-07-01")) for k in POP_MEMBERS]
        if any(v is None for v in row):
            raise ValueError(f"Missing July 1 population for {y}")
        out[y] = [int(v) for v in row]
    order = [list(POP_MEMBERS.values()).index(n) for n in NAMES]
    return {y: [row[i] for i in order] for y, row in out.items()}, {
        "table": "17-10-0009-01", "vectors": [vec[k] for k in POP_MEMBERS], "retrieved": [round(e["fetched_at"]) for e in evidence]}


if __name__ == "__main__":
    with urlopen(Request(URL, headers={"User-Agent": "CanadaAtlas/0.1 public data download"}), timeout=30) as response:
        data = extract(response.read(5_000_000))
    data["population"], data["population_source"] = population(sorted(data["years"]))
    staging = OUT.with_suffix(".part")
    staging.write_text("const atlas=" + json.dumps(data, separators=(",", ":")) + ";\n", encoding="utf-8")
    staging.replace(OUT)
    print(OUT.stat().st_size, "bytes", data["sha256"])
