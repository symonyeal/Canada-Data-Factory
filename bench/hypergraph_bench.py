"""Two-hop traversal over typed hyperedges: SQLite incidence rows vs a DuckDB domain table vs CSR arrays.

Workload. N synthetic scope assertions (notice, product, lot), each a hyperedge with three role-coded members.
Vertex ids are global: notices [0, N/10), products [N/10, N/10 + N/5), lots after that, one lot per assertion.
Product N/10 is a hub present in 1% of assertions. A query returns the set of hyperedges within two hops of a
vertex: edges touching v, then every edge touching any member of those edges.

Each layout runs in its own process (--layout), so peak working set is per layout. Every layout's answer is
compared with the CSR answer both ways for every query; a mismatch aborts.

Protocol: 5 warm-up queries, then 50 timed random vertices (fixed seed) plus the hub, on a warm cache.
Usage: python bench/hypergraph_bench.py [N ...]      (default 100000 1000000)
"""
import ctypes
import json
import os
import subprocess
import sys
import time
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "data" / "bench"
sys.path.insert(0, str(ROOT))


def peak_bytes():
    """Peak working set of this process (Windows), or None elsewhere."""
    if os.name != "nt":
        return None

    class PMC(ctypes.Structure):
        _fields_ = [("cb", ctypes.c_ulong), ("PageFaultCount", ctypes.c_ulong), ("PeakWorkingSetSize", ctypes.c_size_t),
                    ("WorkingSetSize", ctypes.c_size_t), ("a", ctypes.c_size_t), ("b", ctypes.c_size_t),
                    ("c", ctypes.c_size_t), ("d", ctypes.c_size_t), ("PagefileUsage", ctypes.c_size_t),
                    ("PeakPagefileUsage", ctypes.c_size_t)]
    c = PMC()
    c.cb = ctypes.sizeof(PMC)
    k = ctypes.WinDLL("kernel32", use_last_error=True)
    k.GetCurrentProcess.restype = ctypes.c_void_p
    k.K32GetProcessMemoryInfo.argtypes = [ctypes.c_void_p, ctypes.POINTER(PMC), ctypes.c_ulong]
    if not k.K32GetProcessMemoryInfo(k.GetCurrentProcess(), ctypes.byref(c), c.cb):
        return None
    return c.PeakWorkingSetSize


def workload(n, seed=11):
    rng = np.random.default_rng(seed)
    n_not, n_prod = max(1, n // 10), max(1, n // 5)
    notice = rng.integers(0, n_not, n)
    product = n_not + rng.integers(0, n_prod, n)
    hub = n_not
    product[rng.random(n) < 0.01] = hub
    lot = n_not + n_prod + np.arange(n)
    queries = list(rng.integers(0, n_not + n_prod + n, 55)) + [hub]
    return notice, product, lot, n_not + n_prod + n, [int(q) for q in queries], hub


def csr(notice, product, lot, n_vertices):
    from canada_data.graph import Incidence
    n = len(notice)
    edges = np.repeat(np.arange(n), 3)
    members = np.stack([notice, product, lot], 1).ravel()
    roles = np.tile(np.array([0, 1, 2], np.uint8), n)
    return Incidence(edges, members, roles, n_vertices)


def run(layout, n):
    notice, product, lot, nv, queries, hub = workload(n)
    d = OUT / f"n{n}"
    d.mkdir(parents=True, exist_ok=True)
    t0 = time.perf_counter()
    if layout == "csr":
        inc = csr(notice, product, lot, nv)
        files = {}
        for k in ("edge_ptr", "member", "role", "vert_ptr", "vert_edges"):
            np.save(d / f"{k}.npy", getattr(inc, k))
            files[k] = d / f"{k}.npy"
        build = time.perf_counter() - t0
        disk = sum(p.stat().st_size for p in files.values())
        q = lambda v: inc.two_hop_edges(v)
    elif layout == "sqlite":
        import sqlite3
        p = d / "incidence.sqlite"
        p.unlink(missing_ok=True)
        db = sqlite3.connect(p)
        db.executescript("pragma journal_mode=off; pragma synchronous=off;"
                         "create table participant(edge integer, role integer, vertex integer, primary key(edge, role))"
                         " without rowid;")
        rows = ((int(e), r, int(v)) for e in range(n) for r, v in ((0, notice[e]), (1, product[e]), (2, lot[e])))
        db.executemany("insert into participant values (?,?,?)", rows)
        db.execute("create index participant_vertex on participant(vertex, edge)")
        db.commit()
        build = time.perf_counter() - t0
        disk = p.stat().st_size
        sql = ("select distinct p2.edge from participant p0 join participant p1 on p1.edge=p0.edge "
               "join participant p2 on p2.vertex=p1.vertex where p0.vertex=?")
        q = lambda v: np.array(sorted(e for (e,) in db.execute(sql, (v,))), np.int64)
    elif layout == "duckdb":
        import duckdb
        import pyarrow as pa
        import pyarrow.parquet as pq
        p = d / "scope.parquet"
        pq.write_table(pa.table({"edge": np.arange(n), "notice": notice, "product": product, "lot": lot}), p,
                       compression="zstd")
        con = duckdb.connect()
        con.execute(f"create view scope as select * from read_parquet('{p.as_posix()}')")
        build = time.perf_counter() - t0
        disk = p.stat().st_size
        sql = """with e1 as (select * from scope where notice=$v or product=$v or lot=$v),
                 m as (select notice x from e1 union select product from e1 union select lot from e1)
                 select distinct edge from scope where notice in (select x from m) or product in (select x from m)
                 or lot in (select x from m) order by edge"""
        q = lambda v: np.array([e for (e,) in con.execute(sql, {"v": v}).fetchall()], np.int64)
    else:
        raise SystemExit(f"unknown layout {layout}")
    for v in queries[:5]:
        q(v)
    times, results = [], {}
    for v in queries[5:]:
        t = time.perf_counter()
        r = q(v)
        times.append(time.perf_counter() - t)
        results[v] = r
    peak = peak_bytes() or 0  # before the CSR reference below is built
    if layout != "csr":
        ref = csr(notice, product, lot, nv)
        for v, r in results.items():
            want = ref.two_hop_edges(v)
            if not (np.array_equal(np.sort(r), want)):
                raise SystemExit(f"{layout} disagrees with CSR at vertex {v}: {len(r)} vs {len(want)} edges")
    t = np.array(times[:-1]) * 1000
    return {"layout": layout, "n": n, "memberships": 3 * n, "build_s": round(build, 3), "disk_bytes": disk,
            "bytes_per_assertion": round(disk / n, 1), "p50_ms": round(float(np.percentile(t, 50)), 3),
            "p95_ms": round(float(np.percentile(t, 95)), 3), "hub_ms": round(times[-1] * 1000, 2),
            "hub_edges": int(len(results[hub])), "peak_ws_mb": round(peak / 2**20, 1),
            "agrees_with_csr": True}


if __name__ == "__main__":
    if len(sys.argv) > 2 and sys.argv[1] == "--layout":
        print(json.dumps(run(sys.argv[2], int(sys.argv[3]))))
        sys.exit()
    sizes = [int(x) for x in sys.argv[1:]] or [100_000, 1_000_000]
    out = []
    for n in sizes:
        for layout in ("csr", "sqlite", "duckdb"):
            p = subprocess.run([sys.executable, __file__, "--layout", layout, str(n)], capture_output=True, text=True)
            if p.returncode:
                raise SystemExit(p.stderr or p.stdout)
            out.append(json.loads(p.stdout))
            print(json.dumps(out[-1]))
    import duckdb, numpy, sqlite3
    meta = {"machine": os.environ.get("COMPUTERNAME", "?") and "Windows 11 work laptop", "python": sys.version.split()[0],
            "numpy": numpy.__version__, "duckdb": duckdb.__version__, "sqlite": sqlite3.sqlite_version,
            "date": time.strftime("%Y-%m-%d")}
    (ROOT / "bench" / "results.json").write_text(json.dumps({"meta": meta, "results": out}, indent=1))
