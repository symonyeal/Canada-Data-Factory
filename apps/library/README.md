# canada-data

A Rust library and the `canada` command line for free Canadian sources (Bank of Canada, Statistics Canada, Health Canada, CKAN portals, ECCC), with a local store, batching and replay. No dashboard uses it; it is developed here alongside them. [DESIGN.md](DESIGN.md) is its design and implementation plan.

```text
cargo build --release -p canada-data        # target/release/canada.exe
canada search "taux de change" --lang fr
canada explain boc.valet --series FXUSDCAD,FXEURCAD --from 2024-01-03 --to 2024-01-04   # plan only, no I/O
canada fetch boc.valet --series FXUSDCAD,FXEURCAD --from 2024-01-03 --to 2024-01-04 --pin january-rates
canada --policy offline replay january-rates
canada diff january-rates
canada trace recall:RA-81816                 # recall -> DIN -> lots -> DPD registration, with sources
canada call ckan package_search q=wildfire rows=5 --portal bc
canada call geomet climate-daily CLIMATE_IDENTIFIER=2101300 --cap 100
canada sql "select dataset, count(*) from observations group by 1"
canada import prices prices.csv              # then: canada sql "select * from prices"; canada tables; canada drop prices
canada status
canada gc                                    # delete files the manifest no longer references
```

Exit codes are 0 complete, 2 invalid query, 3 incomplete, 4 unavailable and 5 integrity failure. Results go to stdout and diagnostics to stderr. Rust callers use the same `canada_data::session::Session`.

The tool reuses stored data before it sends any request.

- **Batching.** Requests for the same dataset and date range are combined into one call. Twenty concurrent callers for the same data cause one transfer.
- **Partial ranges.** When some of a range is already stored, only the missing dates are requested.
- **Freshness.** A stored result is reused while it is younger than the dataset's maximum age.
- **Offline mode.** `--policy offline` never uses the network. A missing range fails with exit code 3 and names the missing dates.
- **Replay.** A replay re-checks the stored files' hashes and makes no network requests (both tested offline).

## Sources

| Source | Reached through | Live check on 2026-12-21 |
|---|---|---|
| Bank of Canada Valet (FX, rates, groups) | series fetch, `call valet` | passed |
| Statistics Canada WDS (vectors, cube metadata) | series fetch, `call wds` | passed |
| Health Canada recall notices and daily export | `trace`, `call recalls export` | passed |
| Drug Product Database, Canadian Nutrient File | `trace`, `call dpd`, `call cnf` | passed |
| CKAN: federal, Ontario, Alberta, BC, Quebec, Toronto | `call ckan --portal` | passed |
| ECCC MSC GeoMet OGC API | `call geomet` | passed |
| Open Parliament (third party), Nova Scotia Socrata, BC WFS | `call parl`, `call socrata`, `call wfs` | passed |

`cargo test --release -p canada-data --test live -- --ignored --nocapture` repeats these 22 checks against the live sources. [ledger.csv](ledger.csv) records the state of each of the 295 upstream operations: 27 supported, 6 replaced, 74 merged, 17 unavailable and 171 pending. The state definitions are at the top of [tests/ledger.rs](tests/ledger.rs), which checks the ledger against the DESIGN.md appendix and that every test it names exists. Manitoba, New Brunswick, York Region, IRCC datasets, SDMX and the specialised provincial feeds are still pending. Saskatchewan's portal did not resolve from this network.

## Storage

```text
~/.canada-data/<name>/   (or CANADA_DATA_HOME; --home names a store or a path)
  manifest.sqlite        runs, coverage, pins, revisions, cached lookups, evidence graph, user tables
  blobs/aa/<sha256>      raw responses, stored once by content hash
  parts/<dataset>/<sha256>.parquet   immutable Zstandard Parquet partitions
```

Facts are stored once, in Parquet. DuckDB writes and queries them in place. A new partition becomes visible only after its file and its manifest record are both complete, so an interrupted write leaves the previous state valid. ArcticDB is not used, because its published production licence requires payment. Stores written by the earlier Python version open unchanged: cache keys and assertion version ids are computed from the same text.

Certificates are checked against the operating system's trust store. Office proxies sign traffic with a root that bundled certificate lists lack, and verification stays on.

## Hypergraph

Recall scope, product registration and similar facts are typed hyperedges: one assertion with named roles. A lot code is namespaced by its product, so traversal never joins lots across products. A layout benchmark at 100,000 and 1,000,000 assertions (2026-12-16; its code was archived on 2026-12-20, since traversal stays in SQLite) compared three layouts. Parquet was smallest at 8.2 bytes per assertion. Compressed sparse row (CSR) arrays were fastest, with a two-hop p95 of 0.1 ms. SQLite used the least memory but slowed to 16.6 s on a hub, so traversal skips hubs and reports them.

[tests/fixtures/SOURCES.md](tests/fixtures/SOURCES.md) gives the terms for each test fixture.
