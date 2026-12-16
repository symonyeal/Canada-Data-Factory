"""Local store: one SQLite manifest, content-addressed raw blobs and immutable Zstandard Parquet partitions.

Layout under root:
    manifest.sqlite                 runs, blobs, partitions, coverage, pins, revisions, responses, graph, user tables
    blobs/<aa>/<sha256>             raw response bytes, written once
    parts/<dataset>/<sha256>.parquet

A partition becomes visible only in the manifest transaction that records it, after its file is complete and
renamed, so an interrupted write leaves the previous state queryable. gc() removes files nothing references.

Observation partitions share one schema: series, ref_date (ISO date as published), value (exact decimal text,
null when the publisher withheld it) and status (publisher status or symbol codes, null when none).
"""
import hashlib
import io
import json
import os
import sqlite3
import threading
import time
from datetime import date, timedelta
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq

OBS = pa.schema([("series", pa.string()), ("ref_date", pa.string()), ("value", pa.string()), ("status", pa.string())])

SCHEMA = """
pragma journal_mode=wal;
create table if not exists blob(sha256 text primary key, url text, bytes integer, content_type text, fetched_at real);
create table if not exists partition(id integer primary key, dataset text, path text, sha256 text, rows integer,
    blob text, adapter text, created_at real);
create table if not exists coverage(dataset text, series text, start text, "end" text, partition integer,
    fetched_at real);
create index if not exists coverage_key on coverage(dataset, series);
create table if not exists revision(dataset text, series text, ref_date text, old text, new text,
    old_partition integer, new_partition integer, detected_at real);
create table if not exists response(key text primary key, dataset text, url text, blob text, fetched_at real);
create table if not exists pin(name text primary key, request text, created_at real);
create table if not exists pin_partition(name text, partition integer, sha256 text);
create table if not exists run(id integer primary key, at real, request text, decision text, requests integer,
    bytes integer, status text, detail text);
create table if not exists lease(key text primary key, owner text, expires real);
create table if not exists user_table(name text primary key, path text, sha256 text, rows integer, created_at real);
"""


class IntegrityError(Exception):
    """A stored artifact no longer matches its recorded hash, or a referenced artifact is missing."""


def sha256(b):
    return hashlib.sha256(b).hexdigest()


class Store:
    def __init__(self, root):
        self.root = Path(root)
        (self.root / "blobs").mkdir(parents=True, exist_ok=True)
        (self.root / "parts").mkdir(exist_ok=True)
        self.db = sqlite3.connect(self.root / "manifest.sqlite", check_same_thread=False, isolation_level=None,
                                  timeout=30)
        self.lock = threading.RLock()
        with self.lock:
            self.db.executescript(SCHEMA)

    def close(self):
        self.db.close()

    def q(self, sql, *args):
        with self.lock:
            return self.db.execute(sql, args).fetchall()

    # ---- raw bytes ---------------------------------------------------------------------------------------------
    def put_blob(self, resp):
        h = resp.sha256
        p = self.root / "blobs" / h[:2] / h
        if not p.exists():
            _atomic_write(p, resp.body)
        with self.lock:
            self.db.execute("insert or ignore into blob values (?,?,?,?,?)",
                            (h, resp.url, len(resp.body), resp.content_type, resp.fetched_at))
        return h

    def blob(self, h):
        p = self.root / "blobs" / h[:2] / h
        if not p.exists():
            raise IntegrityError(f"missing blob {h}")
        b = p.read_bytes()
        if sha256(b) != h:
            raise IntegrityError(f"blob {h} does not match its hash")
        return b

    # ---- cached responses for small JSON/HTML lookups ---------------------------------------------------------
    def response(self, key, max_age):
        """(blob hash, fetched_at, fresh) for a cached call, or None."""
        r = self.q("select blob, fetched_at from response where key=?", key)
        if not r:
            return None
        h, t = r[0]
        return h, t, time.time() - t <= max_age

    def put_response(self, key, dataset, resp):
        h = self.put_blob(resp)
        with self.lock:
            self.db.execute("insert or replace into response values (?,?,?,?,?)",
                            (key, dataset, resp.url, h, resp.fetched_at))
        return h

    # ---- observation partitions --------------------------------------------------------------------------------
    def write_partition(self, dataset, table, blob, covered, adapter, fetched_at, fail_before_commit=False):
        """Write an observation table and record its coverage atomically; return the partition id.

        covered : [(series, start, end)], closed day intervals this response answers in full.
        fail_before_commit : test hook that simulates a crash after the file is renamed.
        """
        table = table.cast(OBS).sort_by([("series", "ascending"), ("ref_date", "ascending")])
        buf = io.BytesIO()
        pq.write_table(table, buf, compression="zstd")
        raw = buf.getvalue()
        h = sha256(raw)
        path = self.root / "parts" / dataset / f"{h}.parquet"
        if not path.exists():
            _atomic_write(path, raw)
        if fail_before_commit:
            raise OSError("simulated interruption before manifest commit")
        series = sorted({s for s, _, _ in covered})
        previous = self.read(dataset, series, min(a for _, a, _ in covered), max(b for _, _, b in covered)) \
            if covered else None
        with self.lock:
            cur = self.db.cursor()
            cur.execute("begin immediate")
            try:
                cur.execute("insert into partition(dataset,path,sha256,rows,blob,adapter,created_at) values (?,?,?,?,?,?,?)",
                            (dataset, str(path.relative_to(self.root)), h, table.num_rows, blob, adapter, fetched_at))
                pid = cur.lastrowid
                cur.executemany("insert into coverage values (?,?,?,?,?,?)",
                                [(dataset, s, a, b, pid, fetched_at) for s, a, b in covered])
                if previous is not None and previous.num_rows:
                    old = {(r["series"], r["ref_date"]): (r["value"], r["_partition"]) for r in previous.to_pylist()}
                    cur.executemany("insert into revision values (?,?,?,?,?,?,?,?)", [
                        (dataset, r["series"], r["ref_date"], old[k][0], r["value"], old[k][1], pid, fetched_at)
                        for r in table.to_pylist() if (k := (r["series"], r["ref_date"])) in old
                        and old[k][0] != r["value"]])
                cur.execute("commit")
            except BaseException:
                cur.execute("rollback")
                raise
        return pid

    def coverage(self, dataset, series, min_fetched=0.0):
        """Closed day intervals for one series fetched at or after min_fetched."""
        return [(date.fromisoformat(a), date.fromisoformat(b)) for a, b in self.q(
            'select start, "end" from coverage where dataset=? and series=? and fetched_at>=?',
            dataset, series, min_fetched)]

    def read(self, dataset, series, start, end, partitions=None):
        """Latest value per (series, ref_date) within [start, end], from the given or all partitions.

        Adds _partition, the id of the partition each row came from.
        """
        if partitions is None:
            rows = self.q("select distinct p.id, p.path, p.sha256 from partition p join coverage c on c.partition=p.id "
                          f"where p.dataset=? and c.series in ({','.join('?' * len(series))})", dataset, *series)
        else:
            rows = self.q(f"select id, path, sha256 from partition where id in ({','.join('?' * len(partitions))})",
                          *partitions)
        # Built from buffers, take and concat only: pa.array, pa.scalar, from_pylist and read_table all import
        # pandas when it is installed, about 2.5 s cold.
        tables = []
        for pid, path, _ in sorted(rows):
            t = pq.ParquetFile(self.root / path).read()
            tables.append(t.append_column("_partition", ints([pid] * t.num_rows)))
        if not tables:
            return OBS.append(pa.field("_partition", pa.int64())).empty_table()
        t = pa.concat_tables(tables)
        ser, ref = t.column("series").to_pylist(), t.column("ref_date").to_pylist()
        want, best = set(series), {}
        for i, (s, d) in enumerate(zip(ser, ref)):  # later partitions overwrite earlier ones
            if s in want and start <= d[:10] <= end:
                best[(s, d)] = i
        return t.take(ints([best[k] for k in sorted(best)]))

    def verify_partition(self, pid):
        r = self.q("select path, sha256 from partition where id=?", pid)
        if not r:
            raise IntegrityError(f"partition {pid} is not in the manifest")
        p = self.root / r[0][0]
        if not p.exists() or sha256(p.read_bytes()) != r[0][1]:
            raise IntegrityError(f"partition {pid} file is missing or altered")
        return r[0][1]

    # ---- pins, leases, runs ----------------------------------------------------------------------------------
    def pin(self, name, request, partitions):
        hashes = [self.verify_partition(p) for p in partitions]
        with self.lock:
            cur = self.db.cursor()
            cur.execute("begin immediate")
            cur.execute("delete from pin_partition where name=?", (name,))
            cur.execute("insert or replace into pin values (?,?,?)", (name, json.dumps(request), time.time()))
            cur.executemany("insert into pin_partition values (?,?,?)", list(zip([name] * len(partitions), partitions, hashes)))
            cur.execute("commit")

    def pinned(self, name):
        r = self.q("select request from pin where name=?", name)
        if not r:
            raise KeyError(f"no pin named {name!r}")
        return json.loads(r[0][0]), [p for (p,) in self.q("select partition from pin_partition where name=?", name)]

    def acquire(self, key, owner, ttl=120.0, wait=130.0):
        """Cross-process lease; returns once held. An expired lease is taken over."""
        t0 = time.time()
        while True:
            now = time.time()
            with self.lock:
                cur = self.db.cursor()
                cur.execute("begin immediate")
                cur.execute("delete from lease where key=? and expires<?", (key, now))
                cur.execute("insert or ignore into lease values (?,?,?)", (key, owner, now + ttl))
                got = cur.execute("select owner from lease where key=?", (key,)).fetchone()[0] == owner
                cur.execute("commit")
            if got or now - t0 > wait:
                return got
            time.sleep(0.05)

    def release(self, key, owner):
        with self.lock:
            self.db.execute("delete from lease where key=? and owner=?", (key, owner))

    def log(self, request, decision, requests, nbytes, status, detail=""):
        with self.lock:
            return self.db.execute("insert into run(at,request,decision,requests,bytes,status,detail) values (?,?,?,?,?,?,?)",
                                   (time.time(), json.dumps(request), decision, requests, nbytes, status, detail)).lastrowid

    def gc(self):
        """Delete partition and blob files the manifest no longer references. Returns bytes freed."""
        keep = {self.root / p for (p,) in self.q("select path from partition union select path from user_table")}
        keep |= {self.root / "blobs" / h[:2] / h for (h,) in self.q("select sha256 from blob")}
        freed = 0
        for p in list((self.root / "parts").rglob("*")) + list((self.root / "blobs").rglob("*")):
            if p.is_file() and p not in keep:
                freed += p.stat().st_size
                p.unlink()
        return freed


def ints(values):
    """int64 Arrow array from Python ints without pyarrow's pandas probe."""
    a = np.asarray(values, np.int64)
    return pa.Array.from_buffers(pa.int64(), len(a), [None, pa.py_buffer(a.tobytes())])


def table(rows):
    """Observation table from (series, ref_date, value, status) tuples, via Arrow's JSON reader.

    The JSON reader keeps nulls and avoids pyarrow's pandas probe, which from_pylist triggers.
    """
    import pyarrow.json as pajson
    body = "\n".join(json.dumps(dict(zip(OBS.names, r))) for r in rows).encode()
    if not body:
        return OBS.empty_table()
    return pajson.read_json(io.BytesIO(body), parse_options=pajson.ParseOptions(explicit_schema=OBS)).select(OBS.names)


def _atomic_write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + f".{os.getpid()}.{threading.get_ident()}.part")
    with open(tmp, "wb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def uncovered(start, end, have):
    """[start, end] minus the union of the closed day intervals in have, as sorted closed intervals."""
    one = timedelta(days=1)
    out, cur = [], start
    for a, b in sorted(have):
        if b < cur:
            continue
        if a > end:
            break
        if a > cur:
            out.append((cur, a - one))
        cur = max(cur, b + one)
    if cur <= end:
        out.append((cur, end))
    return out
