"""Series adapters: several series over one date interval in one request.

Each adapter maps (series, start, end) to a URL or payload and parses the response into observation rows
(series, ref_date, value, status). value is the published decimal as text; None means the publisher withheld it.
A date with no row was not published (weekends, holidays, not-yet-released periods).
"""
import json
from decimal import Decimal
from urllib.parse import quote

VALET = "https://www.bankofcanada.ca/valet"
WDS = "https://www150.statcan.gc.ca/t1/wds/rest"


class SourceError(Exception):
    """The response does not match the request (unknown series, date outside the interval, failed status)."""


def valet_url(series, start, end):
    return f"{VALET}/observations/{','.join(series)}/json?start_date={start}&end_date={end}"


def valet_parse(body, series, start, end):
    d = json.loads(body)
    got = set(d.get("seriesDetail", {}))
    if got != set(series):
        raise SourceError(f"Valet returned series {sorted(got)} for {sorted(series)}")
    rows = []
    for o in d["observations"]:
        if not start <= o["d"] <= end:
            raise SourceError(f"Valet date {o['d']} outside {start}..{end}")
        for s in series:
            if s in o:
                v = o[s].get("v")
                rows.append((s, o["d"], v if v not in ("", None) else None, None if v not in ("", None) else "blank"))
    meta = {s: {"label": x.get("label"), "unit": x.get("metadata", {}).get("unit") or x.get("description")}
            for s, x in d["seriesDetail"].items()}
    return rows, meta


def vector_id(s):
    """'v41690973', 'V41690973' or 41690973 -> 'v41690973'."""
    n = int(str(s).lower().removeprefix("v"))
    if n <= 0:
        raise ValueError(f"invalid vector {s!r}")
    return f"v{n}"


def wds_url(series, start, end):
    ids = ",".join(f'"{int(s[1:])}"' for s in series)
    return (f"{WDS}/getDataFromVectorByReferencePeriodRange?vectorIds={quote(ids)}"
            f"&startRefPeriod={start}&endReferencePeriod={end}")


def wds_parse(body, series, start, end):
    """WDS returns floats; 'decimals' gives the published precision, so values are re-quantized exactly."""
    d = json.loads(body, parse_float=Decimal)
    rows, meta = [], {}
    for item in d:
        if item.get("status") != "SUCCESS":
            raise SourceError(f"WDS status {item.get('status')}: {item.get('object')}")
        o = item["object"]
        s = f"v{o['vectorId']}"
        if s not in series:
            raise SourceError(f"WDS returned unrequested vector {s}")
        meta[s] = {"productId": o.get("productId"), "coordinate": o.get("coordinate")}
        for p in o["vectorDataPoint"]:
            ref = p["refPer"]
            if not start <= ref <= end:
                raise SourceError(f"WDS period {ref} outside {start}..{end}")
            v = p["value"]
            if v is not None:
                q = Decimal(1).scaleb(-int(p.get("decimals") or 0))
                v = str(Decimal(v).quantize(q)) if p.get("decimals") is not None else str(v)
            codes = [f"{k}={p[k]}" for k in ("statusCode", "symbolCode") if p.get(k)]
            rows.append((s, ref, v, ";".join(codes) or None))
    return rows, meta


# dataset -> (batch cap, url builder, parser, series normalizer)
ADAPTERS = {
    "boc.valet": (40, valet_url, valet_parse, lambda s: str(s).strip().upper()),
    "statcan.vector": (100, wds_url, wds_parse, vector_id),
}
