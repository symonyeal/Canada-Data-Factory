"""Health Canada sources: recall notices (affected-products table), the daily recall export and the Drug Product
Database. The daily export lists notices without products or lots, so scope comes from each notice page.
"""
import re
from html.parser import HTMLParser

RECALLS = "https://recalls-rappels.canada.ca"
EXPORT = RECALLS + "/sites/default/files/opendata-donneesouvertes/HCRSAMOpenData.json"
DPD = "https://health-products.canada.ca/api/drug/"
DPD_RESOURCES = ("drugproduct", "activeingredient", "company", "status", "route", "schedule", "therapeuticclass",
                 "form", "packaging", "pharmaceuticalstd", "veterinaryspecies")
CNF = "https://food-nutrition.canada.ca/api/canadian-nutrient-file/"
CNF_RESOURCES = ("food", "nutrientamount", "servingsize", "nutrientname", "nutrientgroup", "nutrientsource",
                 "refuseamount", "yieldamount")


def notice_id(x):
    """'RA-81816', 'ra81816' or 81816 -> ('RA-81816', 81816)."""
    m = re.fullmatch(r"(?i)(?:ra-?)?(\d+)", str(x).strip())
    if not m:
        raise ValueError(f"invalid recall id {x!r}")
    return f"RA-{int(m[1])}", int(m[1])


def notice_url(nid, lang="en"):
    return f"{RECALLS}/{lang}/node/{nid}"


class _Tables(HTMLParser):
    """Collect the affected-products table: header cells and data rows, in document order."""

    def __init__(self):
        super().__init__()
        self.section = self.cell = None
        self.header, self.rows, self.row = [], [], None

    def handle_starttag(self, tag, attrs):
        cls = dict(attrs).get("class") or ""
        if tag == "section" and "ar-affected-products" in cls:
            self.section = True
        elif self.section and tag == "tr":
            self.row = []
        elif self.section and tag in ("td", "th"):
            self.cell = [tag, ""]
        elif self.section and tag in ("br", "p") and self.cell and self.cell[1]:
            self.cell[1] += "\n"

    def handle_endtag(self, tag):
        if tag == "section" and self.section:
            self.section = False
        elif self.section and tag in ("td", "th") and self.cell:
            self.row.append(self.cell)
            self.cell = None
        elif self.section and tag == "tr" and self.row is not None:
            if all(t == "th" for t, _ in self.row):
                self.header = [c.strip() for _, c in self.row]
            else:
                self.rows.append([c.strip() for _, c in self.row])
            self.row = None

    def handle_data(self, data):
        if self.cell is not None:
            self.cell[1] += data


def affected_products(html):
    """Rows of the affected-products table as dicts keyed by header; [] when the notice has no table."""
    p = _Tables()
    p.feed(html)
    return [dict(zip(p.header, r)) for r in p.rows if any(r)]


def authorization(text):
    """'DIN 02510375' -> 'din:02510375'; NPN and DIN-HM likewise; None when unrecognised. Keeps leading zeros."""
    m = re.search(r"\b(DIN-HM|DIN|NPN)\s*:?\s*(\d{8})\b", text or "", re.I)
    return f"{m[1].lower()}:{m[2]}" if m else None


def lots(text):
    """Split a lot cell on commas, semicolons, slashes between codes and line breaks."""
    if not text or text.strip().casefold() in ("all lots", "all", "n/a", "-", "tous les lots"):
        return []
    return [x.strip() for x in re.split(r"[,;\n]|\s+and\s+", text) if x.strip()]


def scope_assertions(notice, rows):
    """(fact_key, participants, attrs, locator) for each (product, lot) named in the affected-products table.

    A row naming no lot yields one assertion without a lot; attrs record that lot coverage is unknown unless the
    row says all lots.
    """
    out = []
    for i, r in enumerate(rows, 1):
        lot_col = next((k for k in r if k.lower().startswith("lot")), None)
        auth = authorization(r.get("Market Authorization") or r.get("DIN") or " ".join(r.values()))
        if not auth:
            continue
        attrs = {k: v for k, v in r.items() if k != lot_col}
        names = lots(r.get(lot_col)) if lot_col else []
        all_lots = bool(lot_col) and (r.get(lot_col) or "").strip().casefold() in ("all lots", "all", "tous les lots")
        if not names:
            attrs["lot_coverage"] = "all" if all_lots else "unknown"
            out.append((f"scope|{notice}|{auth}|", [("notice", f"recall:{notice}"), ("product", auth)], attrs,
                        f"affected-products row {i}"))
        for j, lot in enumerate(names, 1):
            out.append((f"scope|{notice}|{auth}|{lot}",
                        [("notice", f"recall:{notice}"), ("product", auth), ("lot", f"lot:{auth.split(':')[1]}/{lot}")],
                        attrs, f"affected-products row {i}, lot {j}"))
    return out


def dpd_url(resource, **params):
    if resource not in DPD_RESOURCES:
        raise ValueError(f"unknown DPD resource {resource!r}; known: {', '.join(DPD_RESOURCES)}")
    q = "&".join(f"{k}={v}" for k, v in {"lang": "en", "type": "json", **params}.items())
    return f"{DPD}{resource}/?{q}"


def cnf_url(resource, **params):
    if resource not in CNF_RESOURCES:
        raise ValueError(f"unknown CNF resource {resource!r}; known: {', '.join(CNF_RESOURCES)}")
    q = "&".join(f"{k}={v}" for k, v in {"lang": "en", "type": "json", **params}.items())
    return f"{CNF}{resource}/?{q}"
