"""Declarative dataset descriptions.

A dataset may be retrieved only when it is free of charge, needs no key and has a terms review date. The registry
owns the allowed hosts, so transport refuses any other destination, including a redirect.
"""
from dataclasses import dataclass, field

DAY = 86_400


@dataclass(frozen=True)
class Dataset:
    id: str
    title: str
    title_fr: str
    publisher: str
    hosts: tuple[str, ...]
    protocol: str
    terms: str
    licence: str
    reviewed: str  # terms review date; empty blocks automated retrieval
    max_age: int  # seconds a fetched response stays fresh
    aliases: tuple[str, ...] = ()
    billing: str = "free"  # only "free" is ever executed
    notes: str = ""
    filters: tuple[str, ...] = field(default=())


OGL = "Open Government Licence - Canada"
BOC_TERMS = "https://www.bankofcanada.ca/terms/"
STATCAN_TERMS = "https://www.statcan.gc.ca/en/terms-conditions/open-licence"
OGL_URL = "https://open.canada.ca/en/open-government-licence-canada"

_D = [
    Dataset("boc.valet", "Bank of Canada Valet series", "Séries Valet de la Banque du Canada", "Bank of Canada",
            ("www.bankofcanada.ca",), "valet", BOC_TERMS, "Bank of Canada terms of use", "2026-12-16", DAY,
            ("exchange rates", "taux de change", "interest rates", "taux d'intérêt", "fx", "boc.fx", "commodity prices",
             "inflation", "cpi"), filters=("series", "start", "end")),
    Dataset("statcan.vector", "Statistics Canada vectors (WDS)", "Vecteurs de Statistique Canada (SWD)",
            "Statistics Canada", ("www150.statcan.gc.ca",), "wds", STATCAN_TERMS, "Statistics Canada Open Licence",
            "2026-12-16", DAY, ("statcan", "statistique canada", "wds", "vector", "vecteur"),
            notes="WDS documents a 25 requests/second per-IP ceiling and 409 during table updates.",
            filters=("series", "start", "end")),
    Dataset("statcan.cube", "Statistics Canada tables (WDS and SDMX)", "Tableaux de Statistique Canada",
            "Statistics Canada", ("www150.statcan.gc.ca",), "wds", STATCAN_TERMS, "Statistics Canada Open Licence",
            "2026-12-16", DAY, ("cube", "table", "tableau", "sdmx")),
    Dataset("hc.recalls", "Recalls and safety alerts", "Rappels et avis de sécurité", "Health Canada",
            ("recalls-rappels.canada.ca",), "http", "https://recalls-rappels.canada.ca/en/terms-and-conditions", OGL,
            "2026-12-16", DAY, ("recall", "rappel", "safety alert", "avis de sécurité")),
    Dataset("hc.dpd", "Drug Product Database", "Base de données sur les produits pharmaceutiques", "Health Canada",
            ("health-products.canada.ca",), "http", "https://health-products.canada.ca/api/documentation/dpd-documentation-en.html",
            OGL, "2026-12-16", 7 * DAY, ("drug", "médicament", "din", "dpd", "bdpp")),
    Dataset("hc.cnf", "Canadian Nutrient File", "Fichier canadien sur les éléments nutritifs", "Health Canada",
            ("food-nutrition.canada.ca",), "http", "https://food-nutrition.canada.ca/api/canadian-nutrient-file/documentation/",
            OGL, "2026-12-16", 30 * DAY, ("nutrient", "nutriment", "food", "aliment", "cnf", "fcen")),
    Dataset("eccc.geomet", "MSC GeoMet OGC API (weather, climate, hydrometric)", "API OGC GeoMet du SMC", "Environment and Climate Change Canada",
            ("api.weather.gc.ca",), "ogcapi", "https://eccc-msc.github.io/open-data/licence/readme_en/", OGL,
            "2026-12-16", 3_600, ("weather", "météo", "climate", "climat", "hydrometric", "aqhi", "geomet")),
    Dataset("openparliament", "Open Parliament (third-party)", "Open Parliament (tiers)", "openparliament.ca",
            ("api.openparliament.ca",), "http", "https://openparliament.ca/api/", "openparliament.ca API terms",
            "2026-12-16", DAY, ("parliament", "parlement", "bills", "projets de loi", "votes", "hansard"),
            notes="Third-party publisher, not the House of Commons."),
    Dataset("ns.socrata", "Nova Scotia open data (Socrata)", "Données ouvertes de la Nouvelle-Écosse", "Province of Nova Scotia",
            ("data.novascotia.ca",), "socrata", "https://novascotia.ca/opendata/licence.asp", "Open Government Licence - Nova Scotia",
            "2026-12-16", DAY, ("nova scotia", "nouvelle-écosse")),
    Dataset("bc.wfs", "BC Geographic Warehouse WFS", "Service WFS de la Colombie-Britannique", "Province of British Columbia",
            ("openmaps.gov.bc.ca",), "wfs", "https://www2.gov.bc.ca/gov/content/data/open-data/open-government-licence-bc",
            "Open Government Licence - British Columbia", "2026-12-16", DAY, ("british columbia wfs", "openmaps")),
]

# CKAN portals share one protocol; each keeps its own terms and host.
PORTALS = {
    "federal": ("open.canada.ca", "/data", "Government of Canada", OGL_URL),
    "ontario": ("data.ontario.ca", "", "Province of Ontario", "https://www.ontario.ca/page/open-government-licence-ontario"),
    "alberta": ("open.alberta.ca", "", "Province of Alberta", "https://open.alberta.ca/licence"),
    "bc": ("catalogue.data.gov.bc.ca", "", "Province of British Columbia",
           "https://www2.gov.bc.ca/gov/content/data/open-data/open-government-licence-bc"),
    "quebec": ("www.donneesquebec.ca", "/recherche", "Gouvernement du Québec", "https://www.donneesquebec.ca/licence/"),
    "toronto": ("ckan0.cf.opendata.inter.prod-toronto.ca", "", "City of Toronto",
                "https://open.toronto.ca/open-data-license/"),
}
for _p, (_h, _, _pub, _t) in PORTALS.items():
    _D.append(Dataset(f"ckan.{_p}", f"{_pub} open data catalogue", f"Catalogue de données ouvertes : {_pub}", _pub, (_h,),
                      "ckan", _t, "Publisher open licence; check each resource", "2026-12-16", DAY,
                      (_p, f"{_p} open data", "ckan")))

DATASETS = {d.id: d for d in _D}


def get(dataset_id):
    """Dataset description, or KeyError naming the known ids."""
    try:
        return DATASETS[dataset_id]
    except KeyError:
        raise KeyError(f"unknown dataset {dataset_id!r}; known: {', '.join(sorted(DATASETS))}") from None


def search(text, lang="en"):
    """Rank exact id, exact alias in either language, then substring matches on titles and aliases."""
    q = text.casefold().strip()
    scored = []
    for d in _D:
        names = [d.title, d.title_fr, *d.aliases]
        if q == d.id:
            rank = 0
        elif any(q == a.casefold() for a in d.aliases):
            rank = 1
        elif any(q in n.casefold() for n in names) or q in d.publisher.casefold():
            rank = 2
        else:
            continue
        scored.append((rank, d.id, d))
    return [{"id": d.id, "title": d.title_fr if lang == "fr" else d.title, "publisher": d.publisher,
             "protocol": d.protocol, "access": "anonymous, free", "licence": d.licence, "terms": d.terms}
            for _, _, d in sorted(scored)]


def allowed_hosts():
    return {h for d in _D if d.billing == "free" and d.reviewed for h in d.hosts}
