# Canada Data Factory

Three dashboards about Canadian places, built from free public data, and the shared code that retrieves that data. Nothing needs an account, an API key or a paid service.

| App | Question it answers | Data | Built by |
| --- | --- | --- | --- |
| [Migration](apps/migration/README.md) ([live](https://symonyeal.github.io/Canada-Data-Factory/migration/)) | Who moves between the 13 provinces and territories, and how each region's balance changed since a chosen year | Statistics Canada 17-10-0022 and 17-10-0009, 2000/01 to 2025/26, shipped with the page | Rust (`apps/migration`) |
| [Regional profiles](apps/regions/README.md) ([live](https://symonyeal.github.io/Canada-Data-Factory/regions/)) | How a province, region, metro area or community compares with similar places on population, jobs, income and housing | Statistics Canada and OECD, queried by the page when a view opens | JavaScript; boundaries by Rust (`apps/regions/tools/boundaries`) |
| [Renter cost burden](apps/rent/README.md) ([live](https://symonyeal.github.io/Canada-Data-Factory/rent/)) | Where renters spend 30 % or more of income on shelter, and how rents, vacancies and housing need differ | 12 Statistics Canada and CMHC tables, Census 2016 and 2021 | Rust (`apps/rent`) |

The apps are served by GitHub Pages from the `gh-pages` branch, which `python pages.py` assembles from `main` (the rent site with only the data generation its manifest names); `git push origin gh-pages` publishes it. Regional profiles and renter cost burden came from their own repositories, whose full history and tags are imported here.

## Shared code

- `crates/statcan` (Rust): HTTP with retries, a download cache that validates a file before accepting it and records its hash and retrieval time, and a streaming reader for Statistics Canada full-table CSV downloads. The migration and rent builds both read their tables through it.
- `canada_data` (Python): a library and command-line tool for free Canadian sources (Bank of Canada, Statistics Canada, Health Canada, CKAN portals, ECCC), with a local store, batching and replay. It is described below.

## Checks

`python gate.py` runs every check and is run by the pre-push hook: Rust format, lints and tests for the workspace; the Python library's tests and source ledger; the migration dashboard in an offline browser against its computed measures; the regional profiles' 81 Node tests; a rebuild of the regions' neighbour files, which must match the committed ones; and two rent builds, which must produce the same manifest byte for byte. With the migration tables cached in `apps/migration/data/raw`, it also rebuilds `flows.js` and requires it unchanged.

## The `canada_data` library and command line

```python
from canada_data import Session, FX, Vectors, Recall

with Session.open("research") as ca:
    print(ca.explain(FX(["FXUSDCAD", "FXEURCAD"], "2024-01-03", "2024-01-04")))   # plan only, no I/O
    rates = ca.fetch(FX(["FXUSDCAD", "FXEURCAD"], "2024-01-03", "2024-01-04"))     # one request when cold
    ca.pin("january-rates", rates)
    print(ca.trace(Recall("RA-81816")).evidence())   # recall -> DIN -> lots -> DPD registration, with sources
    print(ca.sql("select dataset, count(*) from observations group by 1").fetchall())
```

```text
python -m canada_data.cli search "taux de change" --lang fr
python -m canada_data.cli fetch boc.valet --series FXUSDCAD,FXEURCAD --from 2024-01-03 --to 2024-01-04 --pin january-rates
python -m canada_data.cli --policy offline replay january-rates
python -m canada_data.cli diff january-rates
python -m canada_data.cli trace recall:RA-81816
python -m canada_data.cli call ckan package_search q=wildfire rows=5 --portal bc
python -m canada_data.cli call geomet climate-daily CLIMATE_IDENTIFIER=2101300 --cap 100
python -m canada_data.cli status
```

`pip install -e .` installs the same tool as `canada`. Exit codes are 0 complete, 2 invalid query, 3 incomplete, 4 unavailable and 5 integrity failure.

The tool reuses stored data before it sends any request.

- **Batching.** Requests for the same dataset and date range are combined into one call. Twenty concurrent callers for the same data cause one transfer.
- **Partial ranges.** When some of a range is already stored, only the missing dates are requested.
- **Freshness.** A stored result is reused while it is younger than the dataset's maximum age.
- **Offline mode.** `--policy offline` never uses the network. A missing range fails with exit code 3 and names the missing dates.
- **Replay.** A replay re-checks the stored files' hashes and makes no network requests (both tested offline).

### Sources

| Source | Reached through | Live check on 2026-12-16 |
|---|---|---|
| Bank of Canada Valet (FX, rates, groups) | series fetch, `call valet` | passed |
| Statistics Canada WDS (vectors, cube metadata) | series fetch, `call wds` | passed |
| Health Canada recall notices and daily export | `trace`, `call recalls export` | passed |
| Drug Product Database, Canadian Nutrient File | `trace`, `call dpd`, `call cnf` | passed |
| CKAN: federal, Ontario, Alberta, BC, Quebec, Toronto | `call ckan --portal` | passed |
| ECCC MSC GeoMet OGC API | `call geomet` | passed |
| Open Parliament (third party), Nova Scotia Socrata, BC WFS | `call parl`, `call socrata`, `call wfs` | passed |

Run `python live_check.py` to repeat these 22 checks. [ledger.csv](ledger.csv) records the state of each of the 295 upstream operations: 27 supported, 6 replaced, 74 merged, 17 unavailable and 171 pending. The definitions are at the top of [ledger.py](ledger.py). Manitoba, New Brunswick, York Region, IRCC datasets, SDMX and the specialised provincial feeds are still pending. Saskatchewan's portal did not resolve from this network.

### Storage

```text
~/.canada-data/<name>/   (or CANADA_DATA_HOME)
  manifest.sqlite        runs, coverage, pins, revisions, cached lookups, evidence graph, user tables
  blobs/aa/<sha256>      raw responses, stored once by content hash
  parts/<dataset>/<sha256>.parquet   immutable Zstandard Parquet partitions
```

Facts are stored once, in Parquet. DuckDB queries them in place. A new partition becomes visible only after its file and its manifest record are both complete, so an interrupted write leaves the previous state valid. ArcticDB is not used, because its published production licence requires payment.

Certificates are checked against the operating system's trust store through `truststore`. Office proxies sign traffic with a root that Python's own bundle lacks, and verification stays on.

### Hypergraph

Recall scope, product registration and similar facts are typed hyperedges: one assertion with named roles. A lot code is namespaced by its product, so traversal never joins lots across products. A layout benchmark at 100,000 and 1,000,000 assertions (2026-12-16; its code was archived on 2026-12-20, since traversal stays in SQLite) compared three layouts. Parquet was smallest at 8.2 bytes per assertion. Compressed sparse row (CSR) arrays were fastest, with a two-hop p95 of 0.1 ms. SQLite used the least memory but slowed to 16.6 s on a hub, so traversal skips hubs and reports them.

## Data and terms

Statistics Canada data are used under the [Statistics Canada Open Licence](https://www.statcan.gc.ca/en/terms-conditions/open-licence); CMHC and OECD terms are listed in each app's sources. This does not constitute an endorsement by Statistics Canada of this product. [tests/fixtures/SOURCES.md](tests/fixtures/SOURCES.md) gives the terms for each library test fixture.
