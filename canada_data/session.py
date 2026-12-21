"""Session: validate -> plan -> local coverage check -> remote tasks -> commit partitions -> result with evidence.

Policies:
    prefer_fresh  fetch what is missing or older than the dataset's max_age (default)
    allow_stale   use any stored coverage; fetch only what was never stored
    offline       never use the network; a missing interval raises Incomplete with zero requests
"""
import io
import json
import os
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from datetime import date
from pathlib import Path

import pyarrow as pa
import pyarrow.csv as pacsv
import pyarrow.parquet as pq

from . import graph, health, protocols, registry, series as S
from .store import Store, _atomic_write, sha256, uncovered, table as obs_table
from .transport import Response, Transport, Unavailable

POLICIES = ("prefer_fresh", "allow_stale", "offline")
REQUEST_VERSION = 1


class InvalidRequest(ValueError):
    """Exit code 2."""


class Incomplete(Exception):
    """Exit code 3: required inputs are missing under the current policy. missing lists what."""

    def __init__(self, msg, missing):
        super().__init__(msg)
        self.missing = missing


@dataclass(frozen=True)
class Series:
    """Several series of one dataset over a closed date interval."""
    dataset: str
    series: tuple[str, ...]
    start: str
    end: str

    def to_json(self):
        return {"v": REQUEST_VERSION, "kind": "series", "dataset": self.dataset, "series": list(self.series),
                "start": self.start, "end": self.end}

    @staticmethod
    def from_json(d):
        if d.get("v") != REQUEST_VERSION or d.get("kind") != "series":
            raise InvalidRequest(f"unsupported request {d}")
        return Series(d["dataset"], tuple(d["series"]), d["start"], d["end"])


def FX(series, start, end):
    """Bank of Canada Valet series, e.g. FX(["FXUSDCAD", "FXEURCAD"], "2024-01-03", "2024-01-04")."""
    return Series("boc.valet", tuple(series), start, end)


def Vectors(ids, start, end):
    """Statistics Canada vectors by reference period, e.g. Vectors([1, 2], "2025-01-01", "2025-12-31")."""
    return Series("statcan.vector", tuple(ids), start, end)


@dataclass(frozen=True)
class Recall:
    id: str


@dataclass
class Result:
    request: Series
    table: pa.Table
    partitions: tuple[int, ...]
    requests: int
    decision: str
    warnings: list = field(default_factory=list)
    _store: Store | None = None

    def arrow(self):
        return self.table.drop_columns(["_partition"])

    def rows(self):
        return [tuple(r.values()) for r in self.arrow().to_pylist()]

    def evidence(self):
        """Partition -> raw blob -> URL and retrieval time for every row in the result."""
        if not self.partitions:
            return []
        s = self._store
        return [dict(zip(("partition", "sha256", "blob", "url", "fetched_at"), r)) for r in s.q(
            f"select p.id, p.sha256, p.blob, b.url, b.fetched_at from partition p left join blob b on b.sha256=p.blob "
            f"where p.id in ({','.join('?' * len(self.partitions))}) order by p.id", *self.partitions)]

    def to_csv(self, path):
        """CSV plus a companion manifest naming the request, partitions and sources."""
        path = Path(path)
        pacsv.write_csv(self.arrow(), path)
        d = registry.get(self.request.dataset)
        path.with_suffix(".manifest.json").write_text(json.dumps({
            "request": self.request.to_json(), "rows": self.table.num_rows, "evidence": self.evidence(),
            "publisher": d.publisher, "licence": d.licence, "terms": d.terms}, indent=1))


class Session:
    def __init__(self, root, policy="prefer_fresh", transport=None):
        if policy not in POLICIES:
            raise InvalidRequest(f"policy must be one of {POLICIES}")
        self.store = Store(root)
        self.graph = graph.Graph(self.store)
        self.policy = policy
        self._http = transport
        self.owner = f"{os.getpid()}-{uuid.uuid4().hex[:8]}"
        self._locks: dict[str, threading.Lock] = {}
        self._guard = threading.Lock()

    @property
    def http(self):
        """Created on first network use, so offline work never loads the HTTP stack."""
        if self._http is None:
            self._http = Transport()
        return self._http

    @classmethod
    def open(cls, name="default", policy="prefer_fresh", root=None, **kw):
        base = Path(root or os.environ.get("CANADA_DATA_HOME") or Path.home() / ".canada-data")
        return cls(base / name, policy, **kw)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def close(self):
        if self._http is not None:
            self._http.close()
        self.store.close()

    # ---- validation and planning ------------------------------------------------------------------------------
    def _normalize(self, r):
        if not isinstance(r, Series):
            raise InvalidRequest(f"not a series request: {r!r}")
        try:
            d = registry.get(r.dataset)
        except KeyError as e:
            raise InvalidRequest(str(e)) from None
        if r.dataset not in S.ADAPTERS:
            raise InvalidRequest(f"{r.dataset} is not a series dataset")
        try:
            a, b = date.fromisoformat(r.start), date.fromisoformat(r.end)
            norm = S.ADAPTERS[r.dataset][3]
            ser = tuple(dict.fromkeys(norm(s) for s in r.series))
        except ValueError as e:
            raise InvalidRequest(str(e)) from None
        if not ser or a > b:
            raise InvalidRequest("need at least one series and start <= end")
        if d.billing != "free" or not d.reviewed:
            raise Unavailable(f"{d.id} has no reviewed free access route")
        return Series(r.dataset, ser, a.isoformat(), b.isoformat()), d

    def _missing(self, r, d, policy):
        """{series: [uncovered closed intervals]} under the policy."""
        min_fetched = time.time() - d.max_age if policy == "prefer_fresh" else 0.0
        a, b = date.fromisoformat(r.start), date.fromisoformat(r.end)
        out = {}
        for s in r.series:
            gaps = uncovered(a, b, self.store.coverage(r.dataset, s, min_fetched))
            if gaps:
                out[s] = gaps
        return out

    def plan(self, requests, policy=None):
        """Remote tasks for a batch: identical (dataset, interval) gaps across requests are merged and chunked."""
        policy = policy or self.policy
        groups = {}
        normalized = []
        for r in requests:
            r, d = self._normalize(r)
            normalized.append(r)
            for s, gaps in self._missing(r, d, policy).items():
                for a, b in gaps:
                    groups.setdefault((r.dataset, a.isoformat(), b.isoformat()), []).append(s)
        tasks = []
        for (ds, a, b), ser in sorted(groups.items()):
            cap, url, _, _ = S.ADAPTERS[ds]
            ser = sorted(set(ser))
            for i in range(0, len(ser), cap):
                chunk = tuple(ser[i:i + cap])
                tasks.append({"dataset": ds, "series": chunk, "start": a, "end": b, "url": url(chunk, a, b)})
        return normalized, tasks

    def explain(self, *requests):
        """Offline plan: what is local, what would be requested, and the terms that apply. No I/O."""
        normalized, tasks = self.plan(requests)
        return {"policy": self.policy, "requests": [r.to_json() for r in normalized],
                "remote": [{k: t[k] for k in ("dataset", "series", "start", "end", "url")} for t in tasks],
                "estimated_requests": 0 if self.policy == "offline" else len(tasks),
                "offline_missing": [t["series"] for t in tasks] if self.policy == "offline" else [],
                "terms": {r.dataset: registry.get(r.dataset).terms for r in normalized}}

    # ---- fetch ---------------------------------------------------------------------------------------------------
    def _lock(self, key):
        with self._guard:
            return self._locks.setdefault(key, threading.Lock())

    def fetch(self, *requests, policy=None):
        """Result per request (a single Result for one request)."""
        policy = policy or self.policy
        datasets = sorted({r.dataset for r in requests if isinstance(r, Series)})
        locks = [self._lock(d) for d in datasets]
        for l in locks:
            l.acquire()
        held = []
        try:
            for d in datasets:
                if policy != "offline" and self.store.acquire(f"fetch:{d}", self.owner):
                    held.append(d)
            normalized, tasks = self.plan(requests, policy)
            if tasks and policy == "offline":
                missing = [(t["series"], t["start"], t["end"]) for t in tasks]
                self.store.log([r.to_json() for r in normalized], "offline-miss", 0, 0, "incomplete", json.dumps(missing))
                raise Incomplete(f"offline: {len(missing)} interval(s) not stored", missing)
            sent = nbytes = 0
            if tasks:
                n0, b0 = self.http.requests, self.http.bytes
                with ThreadPoolExecutor(max_workers=8) as pool:
                    list(pool.map(self._run_task, tasks))
                sent, nbytes = self.http.requests - n0, self.http.bytes - b0
            decision = "local" if not tasks else f"fetched {len(tasks)} task(s)"
            for r in normalized:
                self.store.log(r.to_json(), decision, sent, nbytes, "complete")
        finally:
            for d in held:
                self.store.release(f"fetch:{d}", self.owner)
            for l in reversed(locks):
                l.release()
        out = []
        for r in normalized:
            t = self.store.read(r.dataset, list(r.series), r.start, r.end)
            parts = tuple(sorted(set(t.column("_partition").to_pylist())))
            got = set(t.column("series").to_pylist())
            warn = [f"{s}: no observations published in {r.start}..{r.end}" for s in r.series if s not in got]
            out.append(Result(r, t, parts, sent, decision, warn, self.store))
        return out[0] if len(out) == 1 else out

    def _run_task(self, t):
        _, _, parse, _ = S.ADAPTERS[t["dataset"]]
        resp = self.http.get(t["url"])
        rows, _meta = parse(resp.body, t["series"], t["start"], t["end"])
        blob = self.store.put_blob(resp)
        self.store.write_partition(t["dataset"], obs_table(rows), blob, [(s, t["start"], t["end"]) for s in t["series"]],
                                   f"{t['dataset']}@1", resp.fetched_at)

    # ---- pins, replay and revisions ----------------------------------------------------------------------------
    def pin(self, name, result):
        self.store.pin(name, result.request.to_json(), list(result.partitions))

    def replay(self, name):
        """The pinned result exactly, from verified local partitions, with zero network requests."""
        req, parts = self.store.pinned(name)
        r = Series.from_json(req)
        for p in parts:
            self.store.verify_partition(p)
        t = self.store.read(r.dataset, list(r.series), r.start, r.end, partitions=parts)
        return Result(r, t, tuple(parts), 0, "replay", [], self.store)

    def diff(self, name, against="latest"):
        """Rows added, removed or changed between a pin and the latest stored or fetched values."""
        old = self.replay(name)
        new = self.fetch(old.request) if against == "latest" else self.replay(against)
        key = lambda t: {(r["series"], r["ref_date"]): r["value"] for r in t.to_pylist()}
        a, b = key(old.table), key(new.table)
        return {"added": sorted(set(b) - set(a)), "removed": sorted(set(a) - set(b)),
                "changed": sorted((k, a[k], b[k]) for k in set(a) & set(b) if a[k] != b[k])}

    def revisions(self, dataset=None):
        return self.store.q("select dataset, series, ref_date, old, new, old_partition, new_partition, detected_at "
                            "from revision where ? is null or dataset=? order by detected_at", dataset, dataset)

    # ---- small lookups (cached JSON or HTML) --------------------------------------------------------------------
    def call(self, dataset, url, payload=None, policy=None, raw=False):
        """Cached lookup for one URL. Returns parsed JSON (or bytes with raw=True) and stores the raw response."""
        policy = policy or self.policy
        d = registry.get(dataset)
        key = json.dumps([dataset, url, payload], sort_keys=True)
        hit = self.store.response(key, d.max_age)
        if hit and (hit[2] or policy != "prefer_fresh"):
            body = self.store.blob(hit[0])
        elif policy == "offline":
            raise Incomplete(f"offline: {url} not stored", [url])
        else:
            resp = self.http.post(url, payload) if payload is not None else self.http.get(url)
            self.store.put_response(key, dataset, resp)
            body = resp.body
        return body if raw else json.loads(body)

    def pages(self, dataset, url, parse, cap=10_000):
        """All items of a paginated reader, each page cached; returns (items, complete)."""
        return protocols.paginate(lambda u: self.call(dataset, u), url, parse, cap)

    # ---- evidence graph ----------------------------------------------------------------------------------------
    def load_recall(self, recall):
        """Fetch a notice page and record one scope assertion per (product, lot). Returns their versions."""
        notice, nid = health.notice_id(recall.id if isinstance(recall, Recall) else recall)
        url = health.notice_url(nid)
        html = self.call("hc.recalls", url, raw=True)
        h = self.store.put_blob(Response(url, 200, html, "text/html", time.time(), 1))
        out = []
        for fk, parts, attrs, loc in health.scope_assertions(notice, health.affected_products(html.decode("utf-8"))):
            out.append(self.graph.assert_("scope", fk, parts, attrs, {
                "blob": h, "url": url, "locator": loc, "retrieved_at": time.time(), "method": "html-table"}))
        return out

    def load_product(self, din):
        """Record the DPD registration for a DIN (leading zeros kept). Returns versions, [] when not found."""
        din = din.split(":")[-1]
        url = health.dpd_url("drugproduct", din=din)
        body = self.call("hc.dpd", url, raw=True)
        h = self.store.put_blob(Response(url, 200, body, "application/json", time.time(), 1))
        out = []
        for i, p in enumerate(json.loads(body)):
            if p["drug_identification_number"] != din:
                continue
            out.append(self.graph.assert_(
                "registered_product", f"registered_product|din:{din}|dpd:{p['drug_code']}",
                [("product", f"din:{din}"), ("drug_code", f"dpd:{p['drug_code']}")],
                {k: p[k] for k in ("brand_name", "company_name", "class_name", "last_update_date")},
                {"blob": h, "url": url, "locator": f"$[{i}]", "retrieved_at": time.time(), "method": "json"}))
        return out

    def trace(self, start, via=("scope", "registered_product"), depth=2, limit=1000):
        """Whole assertions reachable from a recall or entity; loads missing notice and registry evidence first."""
        if isinstance(start, Recall):
            start = f"recall:{health.notice_id(start.id)[0]}"
        loaded = set()

        def expand(e, types):
            if e in loaded or self.policy == "offline":
                return
            loaded.add(e)
            if e.startswith("recall:") and "scope" in types and not self.graph.touching(e, ["scope"]):
                self.load_recall(e.split(":", 1)[1])
            if e.startswith("din:") and "registered_product" in types and not self.graph.touching(e, ["registered_product"]):
                self.load_product(e)
        blocked = set()
        assertions, truncated = self.graph.trace(start, list(via), depth, limit, expand, blocked=blocked)
        return Trace(start, assertions, truncated, sorted(blocked))

    # ---- user tables (replaces upstream datastore create/insert/query/list/schema/drop) -----------------------
    def import_table(self, name, table):
        if not name.isidentifier():
            raise InvalidRequest("table name must be an identifier")
        buf = io.BytesIO()
        pq.write_table(table, buf, compression="zstd")
        h = sha256(buf.getvalue())
        rel = f"parts/user/{h}.parquet"
        _atomic_write(self.store.root / rel, buf.getvalue())
        with self.store.lock:
            self.store.db.execute("insert or replace into user_table values (?,?,?,?,?)",
                                  (name, rel, h, table.num_rows, time.time()))

    def tables(self):
        return self.store.q("select name, rows, sha256 from user_table order by name")

    def drop_table(self, name):
        with self.store.lock:
            self.store.db.execute("delete from user_table where name=?", (name,))

    def sql(self, query=None):
        """DuckDB over read-only views: observations (all datasets), each user table, and the graph tables."""
        import duckdb
        con = duckdb.connect()
        parts = {}
        for ds, p in self.store.q("select dataset, path from partition order by id"):
            parts.setdefault(ds, []).append((self.store.root / p).as_posix())
        selects = [f"select '{ds}' as dataset, * from read_parquet({ps!r})" for ds, ps in parts.items()] or [
            "select null::varchar dataset, null::varchar series, null::varchar ref_date, null::varchar \"value\", "
            "null::varchar status where false"]
        # every stored partition, including superseded values; Session.fetch returns the latest per key
        con.execute("create view observations as " + " union all by name ".join(selects))
        for name, p in self.store.q("select name, path from user_table"):
            con.execute(f"create view {name} as select * from read_parquet('{(self.store.root / p).as_posix()}')")
        return con.sql(query) if query else con


@dataclass
class Trace:
    start: str
    assertions: list
    truncated: bool
    blocked: list = field(default_factory=list)  # hub entities not expanded

    def entities(self, prefix):
        return sorted({p["entity"] for a in self.assertions for p in a["participants"] if p["entity"].startswith(prefix)})

    def evidence(self):
        lines = []
        for a in self.assertions:
            who = ", ".join(f"{p['role']}={p['entity']}" for p in a["participants"])
            for e in a["evidence"]:
                lines.append(f"{a['type']}: {who} <- {e['url']} [{e['locator']}] sha256:{e['blob'][:12]}")
        return "\n".join(lines)
