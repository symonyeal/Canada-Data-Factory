# Hypergraph layout benchmark

`python bench/hypergraph_bench.py 100000 1000000` writes `results.json`. Scratch files go to `data/bench/`, which Git ignores.

## Workload

Synthetic recall scope assertions, each a hyperedge with three members: notice, product and lot. There are N/10 notices and N/5 products, with one lot per assertion. One product is a hub that appears in 1% of assertions. A query returns every hyperedge within two hops of a vertex: the edges that touch it, then every edge that touches any of their members. Each layout runs in its own process. The run uses 5 warm-up queries, then 50 timed random vertices with a fixed seed, then the hub. The cache is warm. SQLite and DuckDB answers are compared both ways with the CSR answer for every query. All agreed.

## Results, 2026-12-16

Windows 11 work laptop, Python 3.14.3, numpy 2.4.4, DuckDB 2.0.1, SQLite 3.50.4.

| N assertions | Layout | Disk bytes per assertion | Build (s) | p50 (ms) | p95 (ms) | Hub (ms) | Peak working set (MB) |
|---:|---|---:|---:|---:|---:|---:|---:|
| 100,000 | CSR arrays (numpy, .npy) | 45.4 | 0.19 | 0.012 | 0.067 | 2.8 | 84 |
| 100,000 | SQLite incidence, indexed | 79.6 | 0.38 | 0.083 | 0.279 | 148 | 88 |
| 100,000 | DuckDB over a Parquet domain table | 10.1 | 0.61 | 20.8 | 27.0 | 27.7 | 178 |
| 1,000,000 | CSR arrays (numpy, .npy) | 45.4 | 1.44 | 0.015 | 0.057 | 81 | 290 |
| 1,000,000 | SQLite incidence, indexed | 85.0 | 4.75 | 0.091 | 0.410 | 15,545 | 295 |
| 1,000,000 | DuckDB over a Parquet domain table | 8.2 | 0.89 | 109 | 158 | 192 | 429 |

The hub query returned 10,395 edges at 100,000 and 103,382 edges at 1,000,000.

## Reading

- **Storage.** The Zstandard Parquet domain table is the smallest: 5.5 times smaller than the CSR files and 10 times smaller than SQLite at a million assertions. Keep facts there.
- **Repeated traversal.** CSR arrays answer a typical two-hop query in about 0.06 ms at p95, 7 times faster than indexed SQLite and 2,700 times faster than DuckDB scans. CSR size matched the design formula 8(E+V+2)+9M exactly: 45,400,000 bytes plus `.npy` headers. Build CSR as a derived, memory-mapped index for repeated research workloads.
- **Hubs.** SQLite's join expands duplicate paths through the hub and took 15.5 s. `Graph.trace` therefore skips any entity above `max_degree` (default 10,000), other than the start, and reports it in `Trace.blocked`.
- **Language.** The numpy CSR already answers in microseconds, so these results give no reason to rewrite traversal in a compiled language.

These figures come from one machine and one synthetic shape. Real snapshots with skewed degrees should be measured again before they are cited.
