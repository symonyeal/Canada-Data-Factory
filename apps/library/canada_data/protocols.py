"""Reusable protocol readers: CKAN, OGC API Features, Socrata, WFS, ArcGIS REST and Open Parliament.

Each reader is a pair: a URL builder for one page, and a function returning (items, next_url) from that page.
paginate() drives them with duplicate-page and repeated-cursor detection and an item cap, and reports whether the
result is complete.
"""
import json
from urllib.parse import urlencode, urljoin

from . import registry


class PagingError(Exception):
    """The source repeated a cursor or a page, so the walk cannot be trusted as complete."""


def paginate(get_json, url, parse, cap=10_000):
    """(items, complete). get_json(url) -> parsed JSON; parse(doc, url) -> (items, next_url or None)."""
    items, seen_urls, seen_pages = [], set(), set()
    while url and len(items) < cap:
        if url in seen_urls:
            raise PagingError(f"repeated cursor {url}")
        seen_urls.add(url)
        page, nxt = parse(get_json(url), url)
        sig = json.dumps(page, sort_keys=True, default=str)
        if page and sig in seen_pages:
            raise PagingError(f"duplicate page at {url}")
        seen_pages.add(sig)
        items.extend(page)
        url = nxt
    return items[:cap], url is None and len(items) <= cap


# ---- CKAN ------------------------------------------------------------------------------------------------------
CKAN_ACTIONS = ("package_search", "package_show", "organization_list", "group_list", "tag_list", "resource_show",
                "datastore_search", "organization_show", "group_show")


def ckan_url(portal, action, **params):
    if portal not in registry.PORTALS:
        raise ValueError(f"unknown CKAN portal {portal!r}; known: {', '.join(registry.PORTALS)}")
    if action not in CKAN_ACTIONS:
        raise ValueError(f"unsupported CKAN action {action!r}; supported: {', '.join(CKAN_ACTIONS)}")
    host, prefix, _, _ = registry.PORTALS[portal]
    return f"https://{host}{prefix}/api/3/action/{action}" + (f"?{urlencode(params)}" if params else "")


def ckan_result(doc):
    if not doc.get("success"):
        raise ValueError(f"CKAN error: {doc.get('error')}")
    return doc["result"]


def ckan_search_parse(rows):
    def parse(doc, url):
        r = ckan_result(doc)
        start = int(dict(p.split("=", 1) for p in url.split("?", 1)[1].split("&")).get("start", 0))
        nxt = start + rows
        more = nxt < r["count"] and r["results"]
        return r["results"], (url.replace(f"start={start}", f"start={nxt}") if more else None)
    return parse


# ---- OGC API Features (MSC GeoMet) -------------------------------------------------------------------------------
GEOMET = "https://api.weather.gc.ca"


def ogc_url(collection, limit=500, **params):
    return f"{GEOMET}/collections/{collection}/items?" + urlencode({"f": "json", "limit": limit, **params})


def ogc_parse(doc, url):
    nxt = next((l["href"] for l in doc.get("links", []) if l.get("rel") == "next"), None)
    feats = doc.get("features", [])
    return feats, (nxt if feats else None)


# ---- Socrata (Nova Scotia) ---------------------------------------------------------------------------------------
SOCRATA = "https://data.novascotia.ca"


def socrata_url(dataset_id, limit=1000, offset=0, **soql):
    q = {"$limit": limit, "$offset": offset, "$order": ":id", **{f"${k}": v for k, v in soql.items()}}
    return f"{SOCRATA}/resource/{dataset_id}.json?{urlencode(q)}"


def socrata_parse(limit):
    def parse(doc, url):
        off = int(url.split("%24offset=")[1].split("&")[0])
        return doc, (url.replace(f"%24offset={off}", f"%24offset={off + limit}") if len(doc) == limit else None)
    return parse


# ---- WFS (BC Geographic Warehouse) ---------------------------------------------------------------------------------
BC_WFS = "https://openmaps.gov.bc.ca/geo/pub/wfs"


def wfs_url(type_name, count=1000, start=0, **params):
    q = {"service": "WFS", "version": "2.0.0", "request": "GetFeature", "typeName": type_name,
         "outputFormat": "json", "count": count, "startIndex": start, "sortBy": "OBJECTID", **params}
    return f"{BC_WFS}?{urlencode(q)}"


def wfs_parse(count):
    def parse(doc, url):
        start = int(url.split("startIndex=")[1].split("&")[0])
        feats = doc.get("features", [])
        return feats, (url.replace(f"startIndex={start}", f"startIndex={start + count}") if len(feats) == count else None)
    return parse


# ---- ArcGIS REST feature layers -------------------------------------------------------------------------------------
def arcgis_url(layer_url, where="1=1", offset=0, count=1000, **params):
    q = {"where": where, "outFields": "*", "f": "json", "resultOffset": offset, "resultRecordCount": count,
         "orderByFields": "OBJECTID", **params}
    return f"{layer_url.rstrip('/')}/query?{urlencode(q)}"


def arcgis_parse(count):
    """ArcGIS signals more rows with exceededTransferLimit rather than a cursor."""
    def parse(doc, url):
        if "error" in doc:
            raise ValueError(f"ArcGIS error: {doc['error']}")
        off = int(url.split("resultOffset=")[1].split("&")[0])
        feats = doc.get("features", [])
        more = doc.get("exceededTransferLimit") and feats
        return feats, (url.replace(f"resultOffset={off}", f"resultOffset={off + count}") if more else None)
    return parse


# ---- Open Parliament -------------------------------------------------------------------------------------------
PARL = "https://api.openparliament.ca"


def parl_url(path, **params):
    return f"{PARL}/{path.strip('/')}/?" + urlencode({"format": "json", "limit": params.pop("limit", 100), **params})


def parl_parse(doc, url):
    nxt = (doc.get("pagination") or {}).get("next_url")
    return doc.get("objects", [doc]), (urljoin(PARL, nxt) if nxt else None)
