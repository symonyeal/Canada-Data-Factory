# Canada Atlas

This repository has two parts. One is an offline dashboard of migration between Canada's 13 provinces and territories. The other is `canada_data`, a Python library and command-line tool that pull free Canadian public data. The tool keeps a local record of each result's sources, so a result can be replayed later. Nothing needs an account, an API key, a paid service or a build step.

## Dashboard

Open [index.html](index.html) from a local checkout in a browser. Keep `atlas.css`, `atlas.js` and `flows.js` beside it. The page needs no network connection.

- **Network and timeline.** Choose a focus region and a direction, then play or scrub through 26 annual periods, 2000/01 to 2025/26.
- **Comparative analytics.** For the focus region and a peer, the panel shows arrivals, departures and net migration. It also shows net migration per 1,000 people, each region's rank of 13 by that rate, and the median rate across all 13 regions. A second table gives the change since a chosen baseline period, in people and in percent. Percentage change is undefined when the baseline is zero.
- **Contribution analysis.** A bar chart shows how much each other region added to or removed from the focus region's change in net migration since the baseline. The bars always sum to the total change, and the page says so.
- **Scenario lab.** Reduce selected routes by a share. Both ends of each route are recomputed and nobody is rerouted. National net migration stays at zero. This is an accounting experiment, not a forecast, and exports label it hypothetical.
- **Exports.** CSV exports carry each value's source and estimate status. The 2025/26 period is preliminary and uses a different data source.

`python gate.py` checks the focus and peer panels (metrics, changes, median, contributions) for two regions against `canada_data/analytics.py`, plus the four scenario kinds on 2025. The 13-region table is counted, not value-checked, and path widths are not checked. It also checks controls, exports, and desktop and phone widths, with the browser offline.

## Library and command line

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

Recall scope, product registration and similar facts are typed hyperedges: one assertion with named roles. A lot code is namespaced by its product, so traversal never joins lots across products. [bench/README.md](bench/README.md) compares three layouts at 100,000 and 1,000,000 assertions. Parquet was smallest at 8.2 bytes per assertion. Compressed sparse row (CSR) arrays were fastest, with a two-hop p95 of 0.1 ms. SQLite used the least memory but slowed to 16.6 s on a hub, so traversal skips hubs and reports them.

## Reproduce

- `python gate.py` runs the 42 unit tests, the ledger check and the offline browser checks. It needs Python, pytest, Playwright and Chrome.
- `python live_check.py` probes every source family through the command line.
- `python refresh.py` rebuilds `flows.js` from the free Statistics Canada tables. It stops if the release notes or the period coverage change.
- `python bench/hypergraph_bench.py` repeats the layout benchmark.
- `python storage_check.py` repeats the encoding comparison.

## Data and terms

The migration data is adapted from [Statistics Canada, Estimates of interprovincial migrants by province or territory of origin and destination, annual](https://www150.statcan.gc.ca/t1/tbl1/en/tv.action?pid=1710002201), and the population data from [table 17-10-0009-01](https://www150.statcan.gc.ca/t1/tbl1/en/tv.action?pid=1710000901). Both are used under the [Statistics Canada Open Licence](https://www.statcan.gc.ca/en/terms-conditions/open-licence). This does not constitute an endorsement by Statistics Canada of this product. [tests/fixtures/SOURCES.md](tests/fixtures/SOURCES.md) gives the terms for each test fixture.

The repository code has no public licence grant.
