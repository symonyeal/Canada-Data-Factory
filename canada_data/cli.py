"""canada: command-line access to the same session as the Python API.

Exit codes: 0 complete, 2 invalid query, 3 incomplete, 4 unavailable, 5 integrity failure.
Results go to stdout; diagnostics go to stderr.
"""
import argparse
import csv
import json
import sys
import time
from pathlib import Path

from . import registry


def _emit(rows, fmt, header=None):
    if fmt == "json":
        json.dump(rows, sys.stdout, ensure_ascii=False, indent=1, default=str)
        print()
    else:
        w = csv.writer(sys.stdout, lineterminator="\n")
        if header:
            w.writerow(header)
        w.writerows(rows)


def main(argv=None):
    p = argparse.ArgumentParser(prog="canada", description=__doc__.split("\n")[0])
    p.add_argument("--home", help="store name or path (default: ~/.canada-data/default or CANADA_DATA_HOME)")
    p.add_argument("--policy", default="prefer_fresh", choices=("prefer_fresh", "allow_stale", "offline"))
    sub = p.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("search"); s.add_argument("text"); s.add_argument("--lang", default="en", choices=("en", "fr"))
    s = sub.add_parser("describe"); s.add_argument("dataset")
    for name in ("fetch", "explain"):
        s = sub.add_parser(name); s.add_argument("dataset"); s.add_argument("--series", required=True)
        s.add_argument("--from", dest="start", required=True); s.add_argument("--to", dest="end", required=True)
        s.add_argument("--format", default="csv", choices=("csv", "json")); s.add_argument("--pin")
    s = sub.add_parser("replay"); s.add_argument("pin"); s.add_argument("--format", default="csv", choices=("csv", "json"))
    s = sub.add_parser("diff"); s.add_argument("pin"); s.add_argument("--against", default="latest")
    s = sub.add_parser("trace"); s.add_argument("start"); s.add_argument("--via", default="scope,registered_product")
    s.add_argument("--depth", type=int, default=2)
    s = sub.add_parser("call", help="cached lookup on a registered source")
    s.add_argument("source", choices=("dpd", "cnf", "ckan", "geomet", "parl", "socrata", "wfs", "wds", "valet", "recalls"))
    s.add_argument("target", help="resource, action, collection, path or method")
    s.add_argument("params", nargs="*", help="key=value")
    s.add_argument("--portal", default="federal"); s.add_argument("--cap", type=int, default=1000)
    sub.add_parser("status")
    s = sub.add_parser("sql"); s.add_argument("query")
    a, extra = p.parse_known_args(argv)  # key=value may follow options in `call`
    if extra and not (a.cmd == "call" and all("=" in x and not x.startswith("-") for x in extra)):
        p.error(f"unrecognized arguments: {' '.join(extra)}")
    if extra:
        a.params += extra
    if a.cmd in ("search", "describe"):  # registry only: no pyarrow or network imports
        return _catalogue(a)
    from .session import Incomplete, InvalidRequest, Session
    from .store import IntegrityError
    from .transport import Unavailable
    EXIT = {InvalidRequest: 2, Incomplete: 3, Unavailable: 4, IntegrityError: 5}
    try:
        home = Path(a.home or "default")
        kw = {"root": home.parent} if len(home.parts) > 1 else {}
        with Session.open(home.name, a.policy, **kw) as ca:
            return _run(ca, a)
    except tuple(EXIT) as e:
        print(f"canada: {type(e).__name__}: {e}", file=sys.stderr)
        if isinstance(e, Incomplete):
            print(json.dumps({"missing": e.missing}, default=str), file=sys.stderr)
        return next(c for t, c in EXIT.items() if isinstance(e, t))
    except KeyError as e:
        print(f"canada: {e}", file=sys.stderr)
        return 2


def _catalogue(a):
    if a.cmd == "search":
        _emit(registry.search(a.text, a.lang), "json")
        return 0
    try:
        d = registry.get(a.dataset)
    except KeyError as e:
        print(f"canada: {e}", file=sys.stderr)
        return 2
    _emit({k: getattr(d, k) for k in d.__dataclass_fields__}, "json")
    return 0


def _run(ca, a):
    from . import health, protocols
    from .session import InvalidRequest, Recall, Series
    if a.cmd in ("fetch", "explain"):
        r = Series(a.dataset, tuple(x for x in a.series.split(",") if x), a.start, a.end)
        if a.cmd == "explain":
            _emit(ca.explain(r), "json")
            return 0
        t0 = time.perf_counter()
        res = ca.fetch(r)
        if a.pin:
            ca.pin(a.pin, res)
        _emit(res.rows() if a.format == "csv" else res.arrow().to_pylist(), a.format, res.arrow().column_names)
        print(f"{res.table.num_rows} rows, {res.requests} remote request(s), {res.decision}, "
              f"{time.perf_counter() - t0:.3f}s", file=sys.stderr)
        for w in res.warnings:
            print("warning:", w, file=sys.stderr)
        return 0
    if a.cmd == "replay":
        res = ca.replay(a.pin)
        _emit(res.rows() if a.format == "csv" else res.arrow().to_pylist(), a.format, res.arrow().column_names)
        return 0
    if a.cmd == "diff":
        _emit(ca.diff(a.pin, a.against), "json")
        return 0
    if a.cmd == "trace":
        start = Recall(a.start.split(":", 1)[1]) if a.start.lower().startswith("recall:") else a.start
        t = ca.trace(start, a.via.split(","), a.depth)
        print(t.evidence())
        return 0
    if a.cmd == "status":
        q = ca.store.q
        _emit({"partitions": q("select dataset, count(*), sum(rows) from partition group by dataset"),
               "last_runs": q("select datetime(at,'unixepoch'), decision, requests, bytes, status from run order by id desc limit 10"),
               "pins": q("select name, datetime(created_at,'unixepoch') from pin"),
               "revisions": q("select count(*) from revision")[0][0],
               "assertions": q("select type, count(*) from assertion where superseded_by is null group by type")}, "json")
        return 0
    if a.cmd == "sql":
        rel = ca.sql(a.query)
        _emit([list(r) for r in rel.fetchall()], "csv", rel.columns)
        return 0
    if a.cmd == "call":
        params = dict(x.split("=", 1) for x in a.params)
        size = int(params.pop("limit", min(a.cap, 500)))  # page size for paged readers
        src, tgt = a.source, a.target
        if src == "dpd":
            out = ca.call("hc.dpd", health.dpd_url(tgt, **params))
        elif src == "cnf":
            out = ca.call("hc.cnf", health.cnf_url(tgt, **params))
        elif src == "ckan":
            out = protocols.ckan_result(ca.call(f"ckan.{a.portal}", protocols.ckan_url(a.portal, tgt, **params)))
        elif src == "geomet":
            out = ca.pages("eccc.geomet", protocols.ogc_url(tgt, size, **params), protocols.ogc_parse, a.cap)
        elif src == "parl":
            out = ca.pages("openparliament", protocols.parl_url(tgt, limit=size, **params), protocols.parl_parse, a.cap)
        elif src == "socrata":
            out = ca.pages("ns.socrata", protocols.socrata_url(tgt, size, **params),
                           protocols.socrata_parse(size), a.cap)
        elif src == "wfs":
            out = ca.pages("bc.wfs", protocols.wfs_url(tgt, size, **params),
                           protocols.wfs_parse(size), a.cap)
        elif src == "wds":
            body = json.loads(params.pop("json")) if "json" in params else None
            url = f"https://www150.statcan.gc.ca/t1/wds/rest/{tgt}"
            out = ca.call("statcan.cube", url, payload=body)
        elif src == "valet":
            out = ca.call("boc.valet", f"https://www.bankofcanada.ca/valet/{tgt.strip('/')}/json")
        else:
            out = ca.call("hc.recalls", health.EXPORT) if tgt == "export" else None
            if out is None:
                raise InvalidRequest("recalls call supports target 'export'")
            out = [r for r in out if all(str(r.get(k, "")).casefold().find(v.casefold()) >= 0 for k, v in params.items())]
        if isinstance(out, tuple):  # paged readers return (items, complete)
            out, complete = out
            print(f"{len(out)} items, {'complete' if complete else 'truncated at --cap'}", file=sys.stderr)
            if not complete and a.policy == "offline":
                return 3
        _emit(out, "json")
        return 0
    return 2


if __name__ == "__main__":
    sys.exit(main())
