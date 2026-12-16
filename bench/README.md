# Hypergraph layout benchmark

`python bench/hypergraph_bench.py 100000 1000000` writes `results.json`. Scratch files go to `data/bench/`, which Git ignores.

## Workload

Synthetic recall scope assertions, each a hyperedge with three members: notice, product and lot. There are N/10 notices and N/5 products, with one lot per assertion. One product is a hub that appears in 1% of assertions. A query returns every hyperedge within two hops of a vertex: the edges that touch it, then every edge that touches any of their members. Each layout runs in its own process. The run uses 5 warm-up queries, then 50 timed random vertices with a fixed seed, then the hub. The cache is warm. SQLite and DuckDB answers are compared both ways with the CSR answer for every query. All agreed.

## Results, 2026-12-16

Windows 11 work laptop, Python 3.14.3, numpy 2.4.4, DuckDB 2.0.1, SQLite 3.50.4.

| N assertions | Layout | Disk bytes per assertion | Build (s) | p50 (ms) | p95 (ms) | Hub (ms) | Peak working set (MB) |
|---:|---|---:|---:|---:|---:|---:|---:|
| 100,000 | CSR arrays (numpy, .npy) | 45.4 | 0.28 | 0.012 | 0.061 | 3.0 | 85 |
| 100,000 | SQLite incidence, indexed | 79.6 | 0.38 | 0.066 | 0.251 | 145 | 53 |
| 100,000 | DuckDB over a Parquet domain table | 10.1 | 0.62 | 19.6 | 21.5 | 30.2 | 160 |
| 1,000,000 | CSR arrays (numpy, .npy) | 45.4 | 1.18 | 0.013 | 0.101 | 56 | 291 |
| 1,000,000 | SQLite incidence, indexed | 85.0 | 4.42 | 0.089 | 0.372 | 16,592 | 78 |
| 1,000,000 | DuckDB over a Parquet domain table | 8.2 | 1.11 | 128 | 210 | 248 | 236 |

Peak working set is the whole process, including the synthetic input arrays every layout builds, and is read before the CSR reference used for validation. An earlier run read it afterwards, which inflated the SQLite and DuckDB figures.

The hub query returned 10,395 edges at 100,000 and 103,382 edges at 1,000,000.

## Reading

- **Storage.** The Zstandard Parquet domain table is the smallest on disk: 5.5 times smaller than the CSR files and 10 times smaller than SQLite at a million assertions. Its `edge` and `lot` columns are sequential integers, which compress almost to nothing; real lot codes are strings, so this understates real size. Parquet holds no inverted index, so it does not replace the CSR files for traversal.
- **Memory.** SQLite has the smallest peak working set, because it pages from disk. CSR holds every array in memory, and the benchmark loads them in memory rather than memory-mapping them from disk; `graph.Incidence` does not memory-map either.
- **Repeated traversal.** CSR arrays answer a typical two-hop query in about 0.01 ms at p50 and 0.1 ms at p95, about 4 times faster than indexed SQLite at p95 and 2,000 times faster than DuckDB scans. CSR size matched the design formula 8(E+V+2)+9M = 45,400,016 bytes, plus five 128-byte `.npy` headers.
- **Hubs.** SQLite's `select distinct` over a triple self-join expands duplicate paths through the hub and took 16.6 s; a deduplicating CTE form was not tried. CSR took 56 ms and DuckDB 248 ms. `Graph.trace` therefore skips any entity above `max_degree` (default 10,000), other than the start, and reports it in `Trace.blocked`.
- **Language.** The numpy CSR answers typical queries in microseconds and the hub in tens of milliseconds, so these results give no reason to rewrite traversal in a compiled language.

These figures come from one machine and one synthetic shape. Real snapshots with skewed degrees should be measured again before they are cited.
