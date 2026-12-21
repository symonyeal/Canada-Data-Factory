# Canada Atlas | Design and implementation plan

## Status

2026-12-16. Phases 1 and 2 meet their exit tests but each lacks one listed item: a size-capped cache (phase 1) and a written pilot report (phase 2). Phases 0, 3, 4 and 6 are partly done. Phase 5 is open, with 171 of the 295 upstream operations pending in ledger.csv. The dashboard now has per-capita rates, a baseline comparison, contribution analysis and the scenario lab. The hypergraph layout benchmark, its CSR arrays, the encoding check and research.py were archived on 2026-12-20 with no product consumer; their results stay below. On the same date the repository became Canada Data Factory, with the migration dashboard in apps/migration and its data built in Rust. Next: SDMX, an ArcGIS host review, geographic crosswalks and the specialised provincial feeds.

## Goal

Make Canadian public data callable from a script, a terminal or a SQL notebook. A researcher can request a series, inspect what will be downloaded, join records from several publishers and reopen exactly the evidence behind a result. A caller who only wants today's exchange rates pays for one small request and no graph construction.

Three questions define success.

1. Can I ask for USD and EUR rates twice, in different programs, with one remote request in total while the data is fresh?
2. Which product and lots did a particular recall name, what did the product register say, and where does each statement come from?
3. If a publisher revises a record, which results actually change, and can I reproduce yesterday's answer?

## Evidence | 2026-12-16

I resolved [upstream HEAD](https://github.com/ReyemTech/mcp-canada/tree/c833eb94f1d6f96ca21e568d94c7353d090ac717) with git ls-remote and inspected that revision's source archive without executing its code. The [README](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/README.md) and repository summary give different totals. The unit below is a Python function decorated with @tool, counted by syntax tree in production modules/**/tools.py and meta/*.py. Example and test directories excluded. The appendix records 295 distinct names. Of those, 286 sit in 19 source modules, six manage local storage and three orchestrate calls. Framework-generated search and dispatch are outside this count. These are declarations, not a count of working endpoints or datasets.

| Observation | Implication for the port |
|---|---|
| [Server lifecycle](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/src/mcp_canada/server.py#L29-L39) creates a client. [Shared HTTP](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/src/mcp_canada/shared/http.py#L76-L105), [Valet](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/src/mcp_canada/modules/bank_of_canada/client.py#L32-L57) and [Toronto](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/src/mcp_canada/modules/toronto/client.py#L113-L137) also open clients inside fetches. | Give one session ownership of connection pools. Measure connections separately from requests. |
| [Memory cache](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/src/mcp_canada/shared/cache.py) checks, fetches and sets. [Batch executor](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/src/mcp_canada/meta/execute_batch.py#L65-L103) already runs calls concurrently and isolates errors. | Keep concurrency and per-step diagnostics. Coalesce concurrent misses and reuse completed downloads after process exit. |
| [StatCan](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/src/mcp_canada/modules/statcan/client.py#L776-L900) already handles bulk vectors and changes. [IRCC](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/src/mcp_canada/modules/ircc/client.py#L13-L48) uses a resource registry. [Storage](https://github.com/ReyemTech/mcp-canada/blob/c833eb94f1d6f96ca21e568d94c7353d090ac717/src/mcp_canada/modules/datastore/tools.py) exposes SQLite operations. | Preserve these useful access patterns. Compile compatible requests together and pass tables directly between stages. |
| A [two-series Valet request](https://www.bankofcanada.ca/valet/observations/FXUSDCAD,FXEURCAD/json?start_date=2024-01-03&end_date=2024-01-04) returned two dates and four cells. On January 3 the USD and EUR values were 1.3356 and 1.4577 CAD respectively. | Use this as a small, auditable test of batching, decimal precision, column identity and replay. Upstream already accepts multiple series. |
| The [legacy recent feed](https://healthycanadians.gc.ca/recall-alert-rappel-avis/api/recent/en) began with recall 76771, timestamp 1635465600 in 2021. The [official portal](https://recalls-rappels.canada.ca/en) listed December 16, 2026 records and daily CSV/JSON downloads. | Check the newest dates, IDs and updates across both feeds. Prefer the official daily export plus detail pages once reconciled. One old first row alone cannot establish the full feed's coverage. |
| [Recall RA-81816](https://recalls-rappels.canada.ca/en/alert-recall/auro-canagliflozin-affected-lots-are-labelled-incorrect-din-found-blister-card) lists DIN 02510375 and two lot codes. A [DPD lookup](https://health-products.canada.ca/api/drug/drugproduct/?lang=en&type=json&din=02510375) returned drug code 99960 and AURO-CANAGLIFLOZIN. | Preserve leading zeros. Use the affected-products table as evidence. The notice concerns an incorrect printed identifier, so a number scraped from prose or packaging is insufficient. |

Some follow-up HTTPS calls to Health Canada failed certificate validation. Keep certificate verification enabled. Recheck the [DPD extract](https://www.canada.ca/en/health-canada/services/drugs-health-products/drug-products/drug-product-database/what-data-extract-drug-product-database.html) and both languages before claiming live coverage. Provider availability across the inventory, comparative latency, storage costs and graph performance are unmeasured.

## Constraints

- No MCP dependency, server process, tool discovery handshake, model, API subscription or remote infrastructure required. Initial target is local Windows with Python 3.14. Check binary dependency availability before committing to packaging.
- Preserve meaningful source operations, bilingual discovery and labels, native identifiers, dates, suppression flags and publisher attribution. Full scope is the pinned inventory. Territories including Yukon are proposed additions after that scope, subject to source review.
- Download on demand. A catalogue entry permits discovery only. A dataset earns query and linkage support through separate tests. Never suggest nationwide coverage from a subset of jurisdictions.
- Keep original code separate. Use upstream as a behaviour reference. Track the MIT notice for any reused code and check each publisher's terms, attribution, retention and redistribution separately. Default to local use. Keep source archives outside version control. Commit only licensed, compact preview extracts.

## Zero-cost access

No paid API, billable overage, trial credit, required payment card, paid tile service or hosted database. The default is anonymous access. Accept a free registration key only when it cannot trigger charges and the user opts in. Otherwise provide a free bulk download or mark the capability unavailable. Never switch to a paid route. Stop on quota exhaustion and offer a dated local snapshot. Keep the access terms URL, review date, quota, redistribution terms and billing classification in the registry. Unknown or changed terms block automated retrieval until reviewed. Recheck on adapter releases. A free endpoint alone does not grant republication rights.

The pinned inventory defines the audit population. Exclude paid-only operations from execution and report them separately. The local preview uses one [free bulk table](https://www150.statcan.gc.ca/t1/tbl1/en/tv.action?pid=1710002201) under the [Statistics Canada Open Licence](https://www.statcan.gc.ca/en/terms-conditions/open-licence). No account, telemetry, map service or internet connection is needed to open it.

## Storage and hypergraph build

[ArcticDB](https://github.com/man-group/ArcticDB#readme) supports local LMDB storage, but its published production licensing requires payment. Exclude it to keep deployment options open. Use SQLite for the manifest and dictionaries, Zstandard-compressed Parquet for immutable facts, and DuckDB as a local query engine. Keep only one durable copy of the normalized facts. Never duplicate the full lake inside DuckDB. Store raw bytes once by content hash when replay requires them. Offer an explicit compact mode that discards unpinned raw files after validation and labels those snapshots as normalized replay only.

A local encoding check on 2026-12-16 used PyArrow 24.0.0 and the same 4,056 rows of period start, origin ID, destination ID and persons. All formats round-tripped. The figures exclude shared names, source metadata and indexes.

| Encoding | Bytes |
|---|---:|
| Headerless CSV, LF | 54,591 |
| Fixed-width little-endian rows | 32,448 |
| Fixed-width rows with DEFLATE wrapped by zlib | 16,765 |
| Parquet with Zstandard | 11,233 |

The script that made this comparison was archived on 2026-12-20. The browser uses a separate 19,124-byte JavaScript matrix including region names, null diagonals and archive hash. These small-table results cannot establish a winner for graph traversal or high-frequency time series.

**Build path.** Stream record batches, validate natural keys and intern typed participants in a persistent dictionary. Sort new assertions by type, period and stable key. Merge deltas against the preceding snapshot and keep unchanged partitions by hash. Avoid one file per day for small feeds. Start with 32–128 MiB compressed files for large tables and compact measured small-file overhead on demand. A single small table stays together.

For a hot snapshot assign dense local IDs and store role-coded membership as edge offsets, participant IDs and role codes. Add reverse offsets and edge IDs only for frequently traversed types. Use 32-bit IDs while counts fit, 64-bit offsets and a checked widening path. With E edges, V vertices and M memberships, two directions cost approximately 8(E+V+2)+9M bytes before dictionaries, metadata and padding, assuming one-byte roles and implicit ordinals. Measure these separately. Memory-map derived arrays and invalidate by partition hash. Do not expand a multi-party event into every pair. Keep measures on fact rows. An origin, destination and period identify a migration event with a count, never individual people.

Test at increasing sizes using bytes per fact, index-to-fact size, peak resident memory, build and update time, and p95 for one-hop, two-hop and time-filtered comparisons. Compare projected SQL, explicit incidence tables and sparse arrays. Keep SQL when the measured benefit cannot justify the added storage. Enforce the total disk cap during staging and compaction, including temporary copies and index rebuilds.

## Comparative analytics

The [Global Flow Monitor](https://globaloilnetwork.staffinganalytics.io/) inspired the linked network, time control and analytics panel. Canada Atlas starts with observed internal migration. The preview is a geographic schematic. It does not estimate trade, predict migration or simulate policy outcomes.

- **Available now.** Select a focus and peer, switch between incoming and outgoing routes, play or scrub through 26 periods, inspect all 12 counterparties, compare arrivals, departures and balances, and export the selected routes. Gap means focus minus peer. The two time series use a common scale. The final period uses preliminary Canada child benefit data. Earlier periods in this preview use tax data.
- **Comparison tools (built 2026-12-16 except vintage checks).** Add a pinned baseline, absolute and percentage changes, peer medians, ranks, per-capita rates and a contribution chart. Require a compatible population denominator and vintage. Return undefined percentage change on zero baseline. The sum of route contributions must reconcile to the change in the region's balance. Distinguish missing observations, suppressed values and genuine zeroes.
- **Geography and time.** Add a locally simplified, licensed vector boundary layer with named regions and keyboard-accessible selection. Keep the schematic for dense routes. Coordinate map, table and trends through a single selection state. Include an exportable evidence drawer with filters, source URLs, revisions, units and excluded observations.
- **Scenario lab (accounting experiment built 2026-12-16).** Start with a transparent accounting experiment. Reduce selected flows by a user-set fraction, preserve the observed baseline and show the unallocated difference. Count each directed route once and recompute both ends. No assumed rerouting or behavioural response. Keep national net migration at zero and show changed gross totals. A later supply model requires matching commodity flows, capacity, stock and calibration evidence. Separate hypothetical runs from observed history in every chart and export.
- **Acceptance.** Verify reversed peers negate the gap, route totals reconcile, a selected year updates every view, and exports preserve the same filters. Test mobile, keyboard and offline use. No paid map tiles, web fonts or external scripts.

## Decisions

| Choice | Reason and condition for reconsideration |
|---|---|
| Python package and thin CLI over one typed query model | Direct calls suit notebooks and automation. A CLI adds process startup, so time it separately. Avoid a second implementation in Rust unless profiling attributes material cost to a specific parser or traversal. |
| HTTPX session, SQLite manifest and search, Parquet data, embedded DuckDB SQL | One writer coordinates snapshots while readers query immutable files. Start with JSON and SQLite for small calls. Load Arrow and DuckDB only for table work. If a plain DuckDB table solves a task, keep it there. |
| Protocol adapters plus dataset descriptions and a few custom parsers | A wrapper per tool duplicates validation, paging and refresh logic. A single generic URL client leaves callers responsible for units, geography and missing values. |
| Typed hyperedges stored as relational rows | A table can express a multi-party fact directly. Shared incidence indexes add reusable reverse lookup and provenance. Benchmark against domain SQL. Skip a dedicated graph service unless it wins a measured workload including maintenance. |
| Deterministic plans, explicit links | Search can suggest a dataset. Only stable identifiers, reviewed crosswalks or declared transformations can create factual joins. Defer embeddings, autonomous text extraction and causal inference. |

## Interfaces

Proposed names are provisional. All examples describe the intended contract.

```python
from canada_data import Session, FX, Recall

with Session.open("research", policy="prefer_fresh") as ca:
    rates = FX(["FXUSDCAD", "FXEURCAD"], start="2024-01-03", end="2024-01-04")
    print(ca.explain(rates))                 # offline plan, known costs and unknowns
    result = ca.fetch(rates)
    table = result.arrow()
    case = ca.trace(Recall("RA-81816"), via=["scope", "registered_product"], depth=2)
    print(case.evidence())
    ca.pin("january-rates", result)
```

```text
canada search "taux de change" --lang fr
canada describe boc.fx
canada fetch boc.fx --series FXUSDCAD,FXEURCAD --from 2024-01-03 --to 2024-01-04 --format csv
canada trace recall:RA-81816 --via scope,registered_product --depth 2
canada diff january-rates --against latest
canada replay january-rates --offline
```

- Search returns stable dataset IDs, publisher, geography, time coverage, available languages, access requirements and supported filters. Rank exact identifier, exact bilingual alias, then local full-text matches. A missing translation carries its original language. Ambiguous place names return choices.
- A versioned JSON request is the common input to Python and CLI. Fields include dataset, selection, predicates, time interval, geography and vintage, language, freshness, optional snapshot and budgets. Validate against the dataset description before I/O. Preserve source order where meaningful. Return typed rows, a manifest ID, coverage, warnings and a record-to-evidence map. Large results stream in batches or return a file handle.
- SQL users open a named snapshot as read-only views such as fx, recall_scope and product. SQL operates locally. Network calls occur only through explicit fetch or refresh. Export CSV with a companion manifest on request, or Parquet with a manifest reference. Keep human diagnostics off stdout.
- Strict mode fails on incomplete required inputs. Explicit partial mode returns each failure, actual coverage and missing partitions. CLI exit codes 0 complete, 2 invalid query, 3 incomplete, 4 unavailable, 5 integrity failure. Example failure: an offline request for an absent day returns the missing interval and zero network calls. No automatic fallback to today's release.

## Execution and data ownership

```text
Python / CLI / saved query
        -> validate -> plan -> local coverage check
                            -> remote tasks for uncovered inputs
        -> decode -> validate -> commit immutable partitions
        -> DuckDB views -> optional relationship views -> result + evidence
```

1. **Registry** owns dataset version, aliases, allowed hosts, protocol, licence, schema, natural key, supported pushdowns, page limits, freshness rule, expected release calendar, parser and test cases. Keep dataset descriptions declarative. Parser code owns exceptional formats. Registry changes invalidate affected plans.
2. **Planner** normalizes dates, identifiers and predicates. Build a dependency DAG, deduplicate identical nodes and merge compatible series with the same source, interval, options and access scope. Apply filters and projections remotely when supported. Otherwise show the local filter and download estimate. Choose point API, batch, incremental update or bulk file using estimated requests, bytes and available partitions. Unknown size requires a streaming cap. Never merge requests across incompatible vintages or access scopes.
3. **Transport** owns one pool per session, per-host concurrency and rate limits, deadlines, conditional GET, bounded retries with jitter and Retry-After. Initial limits are eight concurrent requests total, two per host, three attempts for safe reads, 60 seconds per interactive operation and 100 MiB transferred unless overridden. Provider limits take precedence. Retry only explicitly safe read POSTs. Coalesce equal in-flight requests. Across processes use expiring SQLite leases with generation tokens and recheck after acquiring.
4. **Adapters** own cursors, stable ordering, page deduplication, source timestamps and raw locators. Detect repeated cursors, truncated results, changed totals, missing pages and source revisions mid-read. Restart on inconsistent versions or mark coverage incomplete. For files, verify content type and decompressed size, reject unsafe archive paths and never run workbook macros. Restrict redirects to reviewed destinations. Redact credentials from logs, manifests and cache keys.
5. **Store** writes content-hashed blobs and versioned Parquet partitions to staging on the same volume. Verify schema, keys, counts and checksums before atomic rename and a single SQLite manifest transaction. A crash leaves the old pointer valid. Quarantine malformed inputs. Clean unreferenced files only after checking active readers, leases and pins. A 5 GiB initial local budget evicts unpinned artifacts by last use. Stop if protected data alone fills it.
6. **Refresh** separates request identity from response hash. Key the former by adapter version, normalized arguments, representation, language and nonsecret access scope. A 304 renews validation time only. Reuse unchanged bytes after parser upgrades by rebuilding affected tables. Keep fetched time, publisher release, data period and last confirmed coverage separate. An HTTP success cannot certify current coverage.

[Statistics Canada's WDS guide](https://www.statcan.gc.ca/en/developers/wds/user-guide) documents change lists, a 25 requests/second per-IP ceiling and possible 409 responses during updates. Begin conservatively at two requests/second for this adapter, coordinate local processes and defer locked tables. Reconcile missed days using dated cube changes and refetch affected partitions. For live weather, inspect the [collection metadata](https://api.weather.gc.ca/collections/climate-daily?f=json) and store observation time separately from forecast issue and valid times. Give each dataset a tested expiry policy. Unconfigured freshness means unknown.

### What one call costs

Suppose one notebook requests USD for January 3–4 and another step in the same batch requests EUR for those dates. The planner unions the series, sends the two-series Valet request above, checks both series and both dates, then projects each result back to its caller. If the user later asks for USD alone, a coverage index can answer from the two-series partition even though the request hashes differ. This requires indexing the series and intervals actually covered, including explicit non-trading days. A missing cell with no explanation stays unresolved.

| Local state | Plan | Expected remote work under normal responses |
|---|---|---|
| Empty, both requests known together | One batch and two projections | One GET |
| Fresh partition, different column order | Local projection | None |
| USD fresh, EUR missing | Fetch EUR only and join on date | One GET |
| Expired, online | Revalidate if supported, otherwise fetch again | One request for a compatible batch |
| Expired, offline | Require an explicit pin or allow-stale option and display age | None |

This batching guarantee applies to requests presented together. Independent processes can share a completed partition or coordinate identical misses. They cannot assume knowledge of future requests.

### Maintenance and recovery

The local manifest keeps a run ID, request fingerprint, host, bytes, timing, retries, cache decision, coverage and validation failures. Exclude raw search text and sensitive query parameters from diagnostics. A local status command reports the last successful refresh, source lag, quarantined releases, pinned bytes and outstanding gaps. Default to manual refresh. A saved refresh plan can be run again after interruption using confirmed page checkpoints only when the source version still matches.

Version the request schema, catalogue and disk layout separately. Migrate a copy of the manifest, check referential integrity and switch only after reopening a pinned snapshot. Preserve the old manifest until that check passes. A replay validates all required hashes and reports a missing artifact if retention terms or local loss prevent reconstruction. Never silently substitute a newer version.

## Knowledge hypergraph

A hyperedge is one assertion with several named participants. The role names matter. A vote needs a voter, division, choice and date. A product recall needs a notice, product and scope. Independent pairs lose which choice or lot belongs to which record. A conventional fact table with the same keys preserves that information too. Use the graph when several domains need the same traversal or change tracking.

### Logical schema

| Relation | Key and content |
|---|---|
| dataset, release, partition | Stable dataset ID, publisher revision or observed snapshot ID, licence, parser version, content hash, covered interval, completeness, schema hash and file path |
| entity, alias | Entity ID from namespace, type, native ID and applicable vintage. Aliases carry language, validity and evidence. Keep source IDs even after linking. |
| observation | Series or cube coordinate, geography vintage, population, reference period, release, raw value, exact decimal, multiplier, unit, adjustment, status and locator |
| assertion | Stable fact key from type and source natural key. Immutable version ID from fact key, normalized payload and rule version. Include kind, validity interval, recorded time and supersession link. |
| participant | Assertion version, role, ordinal and entity ID. Unique per version, role and ordinal. Validate required roles, types and multiplicities on every load. |
| evidence | Assertion version, release, blob hash, row or JSON pointer, URL, retrieval time, field and extraction method. Many rows can support one assertion. |
| derivation | Output version, input versions or partition hashes, rule ID, parameters and code version. No cycles. Store exclusions and coverage with the output. |
| crosswalk | Source and target IDs, vintages, basis, weight, method, valid interval and approval state. Never silently equate a region and a station. |

Observed statements, deterministic derivations and proposed matches occupy separate views. An exact source identifier links only within its namespace and valid period. Conflicts survive as parallel assertions. Candidate links require review and stay out of default answers. A correction supersedes a version without overwriting earlier evidence. An as-known query restricts recorded time to the cutoff. A reference-period query restricts event time. If historical versions were never captured or published, report that gap.

### Worked case and counterexample

For RA-81816, emit two scope assertions from the same affected-products row. Keep the common row locator and avoid counting the notice twice.

| Type | Notice | DIN | Lot | Other participant |
|---|---|---|---|---|
| scope | RA-81816 | 02510375 | XQ3025001A | n/a |
| scope | RA-81816 | 02510375 | XQ3025004A | n/a |
| registered_product | n/a | 02510375 | n/a | DPD drug code 99960 |

The first two assertions cite the notice. The third cites a separately observed registry record. The join reports the registry observation date and makes no historical status claim. Absence of a lot means unknown coverage unless the source explicitly says all lots. A synthetic rejection test adds product B and lot C to a different row of the same notice. Traversal from the original DIN must return exactly its two named lots and never C. A join on notice alone would fail this test.

### Physical plan

Keep dense observations in partitioned tables. A series and its dimension members can form one reusable assertion. Resolve individual cells through coordinates and a release pointer on demand. Store sparse events and reviewed links as explicit assertions. Build derived indexes in both directions, (entity, role → assertion) and (assertion → participants). Apply type, date and role restrictions before expanding. Default to two hops, 1,000 assertions and a continuation token tied to the snapshot. Block expansion through generic hubs such as Canada unless requested. Return whole assertions, even on page boundaries.

For repeated research workloads, export a snapshot-specific integer dictionary and sparse incidence arrays with a side table for roles. Compare indexed SQL, adjacency arrays and plain domain joins on identical queries. Reuse existing hypergraph or transversal code only after checking its handling of repeated roles, parallel events and attribution. An unlabelled set projection is lossy. Keep an explicit map back to original assertions.

### Research features in order of value

1. **Revision impact.** Change one StatCan observation. Walk reverse dependencies to find affected charts, derived tables and claims. Recompute only affected partitions, compare outputs by key and show which results actually changed. Distinguish a reissued file from a changed value.
2. **Coverage-aware regional comparisons.** Combine station-days from GeoMet with an official boundary vintage and StatCan population. Select a documented station-to-region rule, report missing days and unmatched regions, and compute region-level summaries before joining population. Two stations must never double a region's population. Report a regional indicator only. Individual exposure and causal effects are outside the evidence.
3. **Minimal evidence sets.** For a result requiring several facts, form one set of eligible source artifacts for each fact. A hitting set intersects every such set. Enumerate inclusion-minimal supporting bundles for small cases, then rank by bytes or refresh cost. If a fact requires two files together, encode the conjunction explicitly. A simple hitting set would be invalid. Test on tiny cases by exhaustive enumeration, cap larger searches and label partial results. Never equate minimal with cheapest or independent.
4. **Resilience analysis.** Group mirrored datasets by originating publisher. Remove one origin at a time and report which queries lose all valid support. Use this to prioritize alternative sources. A mirror can improve availability without providing independent corroboration.

## Port map

Numbers refer to declarations in the appendix. A family shares mechanics. Each dataset retains its own contract.

| Source modules | Proposed implementation and decisive check |
|---|---|
| Bank of Canada 8, StatCan 15 | Valet, WDS and SDMX. Batch series, retain dimensions and scale, compare coordinate and vector reads, exercise revision replay. |
| Recalls 6, Drug Database 8, Nutrient File 8 | Daily files, notice detail and structured lookups. Keep product, lot, ingredient, food, serving and nutrient bases distinct. Reject unqualified unit conversions. |
| Federal CKAN 7, Ontario 6, IRCC 11 | Shared catalogue/resource access plus versioned workbook and CSV layouts. Preserve suppression and rounding. Test shifted headers, bilingual files and revised resources. |
| Weather 34 | Split station, climate, hydrology, forecasts, alerts, marine and derived calculations. Verify availability per collection, time zone, CRS and accumulation window. |
| Open Parliament 10 | Separate third-party publisher. Scope bills to session and ballots to division. Preserve pagination, speaker attribution and riding vintage. |
| Alberta 24, BC 20, Quebec 18 | CKAN, WFS, feature services and custom energy, fire, health and road feeds. Test spatial filters and resource-specific revisions. |
| Manitoba 20, Saskatchewan 13, New Brunswick 22, Nova Scotia 16 | ArcGIS Hub and Server, Socrata, federal catalogue and specialized feeds. Handle transfer limits, object IDs and key requirements explicitly. |
| Toronto 12, York Region 28 | CKAN, GTFS, municipal files and ArcGIS. Namespace transit IDs by feed and version. Include Markham, Newmarket and Aurora. |
| Datastore 6, meta 3 | Replace manual table creation and insertion with local import and materialization. Expose query, list, schema and explicit removal of user-owned views. Map planning, listing and batching to explain, registry and execution. |

Maintain one migration ledger row per declaration with original signature and defaults, source URL, target operation, mappings, language support, access terms, test fixture, divergence, last probe and state. States are pending, supported, merged, replaced, gated and unavailable. A merged operation needs its own behavioural test. A replacement needs evidence of semantic differences. Gated or unavailable items remain visible as gaps. Recompute the inventory on each deliberate upstream upgrade and review additions and removals.

## Phases

Indicative effort for one developer in focused working days. These are planning estimates. Re-estimate after sampling the specialized feeds. No paid services or public deployment are proposed.

- [~] **0. Source audit and baseline, 2–3 days.** Generate the ledger, verify package compatibility, licence and access constraints, record representative public fixtures with hashes and collect direct and upstream baselines. Resolve the recall feed discrepancy or identify the exact blocked route. Exit with a reproducible baseline and exceptions. *2026-12-16: ledger.csv, recorded fixtures with hashes and licence terms are in place. The recall question is settled: the daily export lists notices without products or lots, so scope comes from each notice page. Baselines against the upstream server were not collected.*
- [~] **1. Direct access, 3–5 days.** Implement Valet through Python and CLI, planning, pooling, bounded cache, replay and export. Exit with four correct cells from one cold request, zero requests on a fresh second process and a predictable offline miss. *2026-12-16: exit tests pass. Tests cover four exact cells from one cold request, zero requests from a second session, 20 concurrent callers sharing one request and a named offline miss. A warm fetch from the CLI took 0.075 s and an offline replay 0.50 s end to end, single manual runs with no rerunnable script and not the 50-repetition protocol. The cache has a 100 MB per-request transfer budget, freshness expiry and gc, but no size cap or eviction yet.*
- [~] **2. Evidence pilot, 4–6 days.** Implement narrowly scoped notice and DPD reads, snapshot views, typed scope, provenance and revision diff. Compare domain SQL with incidence traversal. Exit with the two-lot case, negative fixture, interrupted write recovery and a pilot report. If live access fails, label fixture-only results and keep live acceptance open. *2026-12-16: exit cases pass, live and with fixtures. Covered: the two-lot case, the negative fixture, supersession, interrupted-write recovery and tamper detection. The archived layout benchmark compared domain SQL with incidence traversal on synthetic data only; its DuckDB side is an unindexed Parquet scan. The only real-data check is two-hop CSR against SQL on 300 assertions. No separate pilot report was written.*
- [~] **3. Economic and regional analysis, 6–10 days.** Add WDS/SDMX and a GeoMet subset, geographic crosswalks, changes and bilingual search. Deliver a revision report and one population-safe regional comparison. Test a boundary change and a suppressed value. *2026-12-16: WDS vectors, cube metadata, revision detection with diff, the GeoMet reader and bilingual catalogue search are done. The dashboard's per-capita comparison uses one population per region. Still open: SDMX, crosswalks, a boundary-change test and a regional comparison built from station data.*
- [~] **4. Reusable protocols, 8–14 days.** Implement CKAN, ArcGIS, Socrata, WFS and file readers in that order. Demonstrate each on a real dataset and a failure fixture. Reuse across a second jurisdiction wherever available. Expose coverage by dataset. *2026-12-16: CKAN on six portals, Socrata, WFS and OGC API passed live checks and have failure tests. The ArcGIS reader has only offline paging tests; no ArcGIS host has been reviewed. File readers are open.*
- [ ] **5. Remaining operations, 20–45 days provisionally.** Complete the remaining families in the port map, including specialized weather, transport, parliamentary, nutrition and immigration functions. Release by tested family. Reconcile every inventory row and publish a local gap report. Do not declare full functional coverage while gaps remain.
- [~] **6. Optional research, 5–10 days.** Test evidence bundles, origin outages and sparse projections on real snapshots. Retain only features that pass the agreed comparisons. Evaluate Yukon as the first new jurisdiction separately. *2026-12-16: the sparse projection was benchmarked on synthetic data. Minimal evidence bundles and origin outages were written and checked against brute-force enumeration on 300 random synthetic cases, then archived on 2026-12-20 untested on real snapshots. Yukon is already in the migration preview.*

## Acceptance and measurement

| Workload | Gate |
|---|---|
| Two currencies, two dates, 20 identical concurrent callers | One compatible outbound data request on an empty cache with the built-in registry. Report actual retries separately. Verify four cells for every caller. Fresh process replay sends zero requests. |
| Same query through independent direct HTTP, upstream client, upstream server and proposed library/CLI | Same provider fixture, fields and date range. Record cold startup, warm p50/p95, CPU, peak memory, bytes, requests and connections. Isolate protocol overhead from network delay and parsing. |
| Two overlapping ranges and one revised period | Fetch only uncovered partitions where provider granularity permits. Log excess bytes otherwise. Old pin reproduces old values. A revision invalidates dependent outputs only. |
| 100,000 and 1 million synthetic observations, sparse events and a high-degree hub | Compare domain SQL and indexed graph results both ways including multiplicity, roles and provenance. Measure build time, disk, update cost and bounded traversal. Defer secondary indexes if no useful workload wins. |
| Failure suite | Exercise 429, 409, timeout, certificate failure, malformed archive, schema drift, duplicate pages, concurrent writer loss, disk full and interrupted publish. Last valid snapshot remains queryable. No hidden partial success. |
| Port and language checks | Compare nonempty outputs both ways on full keys, values, flags and missingness. Preserve duplicate counts. Deliberately swap two lots, drop a row and change a unit to prove checks fail. Reconcile each difference to publisher evidence. |

Run five warmups and 50 timed repetitions per local fixture and path in randomized blocks, with separate empty-cache and warm-cache trials. Record machine, package versions, commit, fixture hash and configuration. Keep live probes sparse and separate from timing. Proposed pilot targets are under 100 ms warm in-process p95 for the four-cell fixture and under one second for a fresh CLI replay on the target laptop. Report the actual numbers even on failure. No speedup claim without matched runs. If upstream cannot run in the available environment, report that comparison as unmeasured.

## Approval decision

Recommended authorization covers phases 0–2 only, estimated at 9–14 focused days. Deliver a local package, CLI, example notebook, fixture suite, migration ledger, measured comparisons and an evidence report. The next decision is whether to expand coverage and whether indexed traversal earns its cost. If relational views answer the pilot equally well, retain the typed facts and omit the extra index. A graph server, hosted service and public release remain outside the plan.

## Appendix | Pinned operation inventory

Grouped by source directory. Each name below identifies a declaration to reconcile. No support status is implied.

### meta (3)

`execute_batch`, `list_modules`, `plan_query`

### alberta (24)

`alberta_search_datasets`, `alberta_get_dataset_details`, `alberta_query_dataset`, `alberta_list_organizations`, `alberta_list_categories`, `alberta_get_well_licences_today`, `alberta_get_well_licences_archive`, `alberta_get_pipeline_statistics`, `alberta_get_production_volumes`, `alberta_get_active_fires`, `alberta_get_fire_perimeters`, `alberta_get_fire_bans`, `alberta_get_fire_control_orders`, `alberta_get_hospitals`, `alberta_get_ahs_zones`, `alberta_get_health_facilities`, `alberta_get_road_events`, `alberta_get_winter_road_conditions`, `alberta_get_traffic_cameras`, `alberta_get_air_quality_stations`, `alberta_get_water_advisories`, `alberta_get_crop_production`, `alberta_get_population_estimates`, `alberta_get_provincial_parks`

### bank_of_canada (8)

`boc_get_exchange_rates`, `boc_get_interest_rates`, `boc_get_commodity_prices`, `boc_get_inflation_data`, `boc_search_series`, `boc_get_series_metadata`, `boc_get_observations`, `boc_list_groups`

### british_columbia (20)

`bc_search_datasets`, `bc_get_dataset_details`, `bc_query_features`, `bc_list_organizations`, `bc_list_categories`, `bc_get_active_fires`, `bc_get_fire_perimeters`, `bc_get_forest_tenure`, `bc_get_cut_blocks`, `bc_get_protected_areas`, `bc_get_water_wells`, `bc_get_wildfire_weather_stations`, `bc_get_local_parks`, `bc_get_mining_tenure`, `bc_get_fish_habitat`, `bc_get_emergency_rooms`, `bc_get_walk_in_clinics`, `bc_get_highway_profiles`, `bc_get_road_structures`, `bc_get_climate_stations`

### ckan (7)

`ckan_search_datasets`, `ckan_get_dataset_details`, `ckan_list_organizations`, `ckan_search_by_tag`, `ckan_get_resource`, `ckan_list_groups`, `ckan_get_dataset_stats`

### datastore (6)

`ds_create_table`, `ds_insert_data`, `ds_query`, `ds_list_tables`, `ds_get_schema`, `ds_drop_table`

### drug_database (8)

`drug_search`, `drug_get_details`, `drug_get_ingredients`, `drug_get_routes`, `drug_search_companies`, `drug_get_schedule`, `drug_get_therapeutic_class`, `drug_get_status`

### ircc (11)

`ircc_get_permanent_residents`, `ircc_get_study_permits`, `ircc_get_work_permits`, `ircc_get_express_entry`, `ircc_get_tr_to_pr`, `ircc_get_asylum`, `ircc_get_ops`, `ircc_get_afghan`, `ircc_get_adhoc_pr`, `ircc_get_citizenship`, `ircc_list_datasets`

### manitoba (20)

`manitoba_search_datasets`, `manitoba_get_dataset_details`, `manitoba_query_dataset`, `manitoba_list_organizations`, `manitoba_list_categories`, `manitoba_get_flood_alerts`, `manitoba_get_river_stations`, `manitoba_get_provincial_waterways`, `manitoba_get_drought_status`, `manitoba_get_ag_weather_stations`, `manitoba_get_livestock_prices`, `manitoba_get_crop_regions`, `manitoba_get_provincial_parks`, `manitoba_get_fisheries_data`, `manitoba_get_provincial_forests`, `manitoba_get_surgical_wait_times`, `manitoba_get_health_facilities`, `manitoba_get_road_events`, `manitoba_get_winter_road_conditions`, `manitoba_get_traffic_cameras`

### new_brunswick (22)

`nb_get_crown_land`, `nb_search_datasets`, `nb_get_dataset_details`, `nb_query_dataset`, `nb_list_organizations`, `nb_list_categories`, `nb_search_gnb_socrata_datasets`, `nb_query_gnb_socrata_dataset`, `nb_list_geonb_services`, `nb_get_geonb_service_layers`, `nb_query_geonb_layer`, `nb_get_flood_hazard_areas`, `nb_get_historical_floods`, `nb_get_wetlands`, `nb_get_contaminated_sites`, `nb_get_parcels`, `nb_get_civic_addresses`, `nb_get_health_facilities`, `nb_get_public_schools`, `nb_get_road_events`, `nb_get_winter_road_conditions`, `nb_get_traffic_cameras`

### nova_scotia (16)

`ns_search_datasets`, `ns_get_dataset_details`, `ns_query_dataset`, `ns_list_organizations`, `ns_list_categories`, `ns_get_marine_aquaculture_leases`, `ns_get_landbased_aquaculture_licenses`, `ns_get_fish_hatchery_stocking`, `ns_get_aquaculture_production`, `ns_get_water_quality_monitoring`, `ns_get_boil_water_advisories`, `ns_get_protected_areas`, `ns_get_air_quality_stations`, `ns_get_health_facilities`, `ns_get_vital_statistics`, `ns_get_chronic_disease_prevalence`

### nutrient_file (8)

`nutrient_search_foods`, `nutrient_get_food_details`, `nutrient_get_nutrient_amounts`, `nutrient_get_serving_sizes`, `nutrient_search_by_food_group`, `nutrient_list_nutrients`, `nutrient_list_food_groups`, `nutrient_compare_foods`

### ontario (6)

`ontario_search_datasets`, `ontario_get_dataset_details`, `ontario_get_resource`, `ontario_list_organizations`, `ontario_get_dataset_stats`, `ontario_get_population_projections`

### open_parliament (10)

`parl_search_bills`, `parl_get_bill_details`, `parl_get_politicians`, `parl_search_by_riding`, `parl_get_party_members`, `parl_get_votes`, `parl_get_voting_record`, `parl_get_debates`, `parl_search_hansard`, `parl_get_ballots`

### quebec (18)

`quebec_search_datasets`, `quebec_get_dataset_details`, `quebec_query_dataset`, `quebec_list_organizations`, `quebec_list_categories`, `quebec_get_health_installations`, `quebec_get_er_wait_times`, `quebec_get_population_by_municipality`, `quebec_get_road_conditions`, `quebec_get_road_works`, `quebec_get_road_events`, `quebec_get_bridge_structures`, `quebec_get_forest_fires_history`, `quebec_get_air_quality_stations`, `quebec_get_air_quality_index`, `quebec_get_water_quality_monitoring`, `quebec_get_electricity_data`, `quebec_get_protected_areas`

### recalls (6)

`recalls_get_recent`, `recalls_search`, `recalls_get_details`, `recalls_get_food`, `recalls_get_vehicles`, `recalls_get_health_products`

### saskatchewan (13)

`saskatchewan_search_datasets`, `saskatchewan_get_dataset_details`, `saskatchewan_query_dataset`, `saskatchewan_list_organizations`, `saskatchewan_list_categories`, `saskatchewan_get_crop_yields`, `saskatchewan_get_grain_elevators`, `saskatchewan_get_mineral_mines`, `saskatchewan_get_fire_bans`, `saskatchewan_get_historic_wildfires`, `saskatchewan_get_air_quality`, `saskatchewan_get_wsa_stations`, `saskatchewan_get_wsa_reservoirs`

### statcan (15)

`sc_search_cubes`, `sc_get_cube_metadata`, `sc_get_code_sets`, `sc_get_series_info_by_vector`, `sc_get_series_info_by_coord`, `sc_get_data_by_vector`, `sc_get_data_by_coord`, `sc_get_data_by_date_range`, `sc_get_bulk_vector_data`, `sc_get_changed_series`, `sc_get_changed_cubes`, `sc_get_sdmx_structure`, `sc_get_sdmx_data`, `sc_get_sdmx_vector_data`, `sc_fetch_vectors_to_store`

### toronto (12)

`toronto_search_datasets`, `toronto_get_dataset_details`, `toronto_get_resource`, `toronto_list_organizations`, `toronto_get_dataset_stats`, `toronto_get_ttc_stops`, `toronto_get_ttc_routes`, `toronto_get_neighbourhood_profile`, `toronto_compare_neighbourhoods`, `toronto_get_311_requests`, `toronto_get_rentsafe_evaluations`, `toronto_get_short_term_rentals`

### weather (34)

`wx_get_aqhi`, `wx_get_aqhi_forecast`, `wx_get_aqhi_history`, `wx_get_climate_daily`, `wx_get_climate_monthly`, `wx_get_climate_normals`, `wx_get_climate_projections`, `wx_get_drought_index`, `wx_compare_climate_periods`, `wx_get_climate_trends`, `wx_list_collections`, `wx_get_collection_items`, `wx_get_current_conditions`, `wx_get_forecast`, `wx_get_weather_alerts`, `wx_search_stations`, `wx_get_station_data`, `wx_get_water_levels`, `wx_get_water_flow`, `wx_get_daily_mean_water`, `wx_search_hydro_stations`, `wx_get_flood_risk`, `wx_get_marine_forecast`, `wx_get_hurricane_tracks`, `wx_get_thunderstorm_outlook`, `wx_get_radar_data`, `wx_get_lightning`, `wx_get_uv_index`, `wx_get_snow_depth`, `wx_get_snow_water_equivalent`, `wx_get_weather_summary`, `wx_get_historical_extremes`, `wx_get_growing_season`, `wx_get_heating_cooling_days`

### york_region (28)

`york_region_search_datasets`, `york_region_get_dataset_details`, `york_region_query_features`, `york_region_list_organizations`, `york_region_list_categories`, `markham_search_datasets`, `markham_get_dataset_details`, `markham_query_features`, `markham_list_organizations`, `markham_list_categories`, `newmarket_search_datasets`, `newmarket_get_dataset_details`, `newmarket_query_features`, `newmarket_list_organizations`, `newmarket_list_categories`, `aurora_search_datasets`, `aurora_get_dataset_details`, `aurora_query_features`, `aurora_list_organizations`, `aurora_list_categories`, `york_region_get_transit_stops`, `york_region_get_transit_routes`, `york_region_get_road_network`, `york_region_get_public_health`, `york_region_get_census_demographics`, `york_region_get_waste_data`, `markham_get_addresses`, `markham_get_road_network`
