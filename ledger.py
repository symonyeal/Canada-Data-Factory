"""Generate ledger.csv: one row per pinned upstream operation (DESIGN.md appendix) with its state in this port.

States (DESIGN.md "Port map"):
    supported    implemented here with an offline test or a passing live_check.py entry named in `test`
    replaced     a different local operation with documented semantic differences (`note`)
    merged       served by a shared reader whose live check passed for the same portal, collection or API; no
                 operation-specific test yet
    pending      route unknown, unreviewed host or not implemented
    unavailable  the source failed from this network on 2026-12-16 (`note`)
Run with --check to fail when the appendix and the ledger disagree in count.
"""
import csv
import re
import sys
from pathlib import Path

ROOT = Path(__file__).parent
CKAN_GENERIC = {"search_datasets": "package_search", "get_dataset_details": "package_show",
                "list_organizations": "organization_list", "list_categories": "group_list",
                "get_resource": "resource_show", "get_dataset_stats": "package_search rows=0",
                "query_dataset": "datastore_search", "search_by_tag": "package_search fq=tags:", "list_groups": "group_list"}
CKAN_PORTAL = {"ckan": "federal", "ontario": "ontario", "alberta": "alberta", "bc": "bc", "quebec": "quebec",
               "toronto": "toronto"}
LIVE = "live_check.py"
CKAN_LIVE = {("federal", "search_datasets"), ("ontario", "search_datasets"), ("alberta", "list_organizations"),
             ("bc", "search_datasets"), ("quebec", "search_datasets"), ("toronto", "search_datasets")}

# operation -> (state, target, test, note); anything unlisted falls through to the family rules below
RULES = {
    "execute_batch": ("supported", "Session.fetch(*requests)", "test_batch_merges_compatible_requests_and_projects_each", ""),
    "list_modules": ("supported", "canada search / registry.search", "test_cli_exit_codes", ""),
    "plan_query": ("supported", "Session.explain", "test_explain_is_offline_and_shows_one_merged_request", ""),
    "ds_create_table": ("replaced", "Session.import_table", "test_user_tables", "whole immutable Parquet table, no empty schema"),
    "ds_insert_data": ("replaced", "Session.import_table", "test_user_tables", "re-import replaces; no row-level insert"),
    "ds_query": ("replaced", "Session.sql / canada sql", "test_user_tables", "DuckDB SQL over read-only views"),
    "ds_list_tables": ("replaced", "Session.tables", "test_user_tables", ""),
    "ds_get_schema": ("replaced", "Session.sql('describe <t>')", "test_user_tables", ""),
    "ds_drop_table": ("replaced", "Session.drop_table", "test_user_tables", "files removed by Store.gc"),
    "boc_get_exchange_rates": ("supported", "FX / Series boc.valet", "test_cold_request_then_fresh_second_process_sends_nothing; " + LIVE, ""),
    "boc_get_observations": ("supported", "Series boc.valet", LIVE, ""),
    "boc_list_groups": ("supported", "canada call valet lists/groups", LIVE, ""),
    "boc_get_interest_rates": ("merged", "Series boc.valet e.g. V39079", "", "same adapter as FX"),
    "boc_get_commodity_prices": ("merged", "canada call valet observations/group/BCPI_MONTHLY", "", ""),
    "boc_get_inflation_data": ("merged", "canada call valet observations/group/CPI_MONTHLY", "", ""),
    "boc_search_series": ("merged", "canada call valet lists/series", "", "local filter"),
    "boc_get_series_metadata": ("merged", "canada call valet series/<id>", "", ""),
    "sc_get_data_by_vector": ("supported", "Vectors / Series statcan.vector", "test_wds_values_are_requantized_exactly_and_suppression_kept; " + LIVE, ""),
    "sc_get_data_by_date_range": ("supported", "Vectors(ids, start, end)", LIVE, ""),
    "sc_fetch_vectors_to_store": ("supported", "Session.fetch(Vectors(...))", LIVE, "stored as Parquet partitions"),
    "sc_get_cube_metadata": ("supported", "canada call wds getCubeMetadata", LIVE, ""),
    "sc_get_series_info_by_coord": ("merged", "canada call wds getSeriesInfoFromCubePidCoord", "", "no caller since 2026-12-20: the migration build reads the full table 17-10-0009; no offline test"),
    "sc_get_bulk_vector_data": ("merged", "canada call wds getBulkVectorDataByRange", "", ""),
    "sc_get_series_info_by_vector": ("merged", "canada call wds getSeriesInfoFromVector", "", ""),
    "sc_get_data_by_coord": ("merged", "canada call wds getDataFromCubePidCoordAndLatestNPeriods", "", ""),
    "sc_get_code_sets": ("merged", "canada call wds getCodeSets", "", ""),
    "sc_get_changed_series": ("merged", "canada call wds getChangedSeriesList", "", ""),
    "sc_get_changed_cubes": ("merged", "canada call wds getChangedCubeList/<date>", "", ""),
    "sc_search_cubes": ("merged", "canada call wds getAllCubesListLite", "", "local filter"),
    "sc_get_sdmx_structure": ("pending", "", "", "SDMX endpoints not yet registered"),
    "sc_get_sdmx_data": ("pending", "", "", "SDMX endpoints not yet registered"),
    "sc_get_sdmx_vector_data": ("pending", "", "", "SDMX endpoints not yet registered"),
    "recalls_get_details": ("supported", "Session.load_recall / canada trace", "test_trace_recall_to_lots_and_registry; " + LIVE, "affected-products table parsed"),
    "recalls_search": ("supported", "canada call recalls export <field>=<text>", LIVE, "daily export, local filter"),
    "recalls_get_recent": ("merged", "canada call recalls export", "", "sort by Last updated"),
    "recalls_get_food": ("merged", "canada call recalls export Organization=CFIA", "", ""),
    "recalls_get_vehicles": ("merged", "canada call recalls export Organization=TC", "", "Transport Canada rows in the same export"),
    "recalls_get_health_products": ("merged", "canada call recalls export Category=Drugs", "", ""),
    "drug_get_details": ("supported", "Session.load_product / canada call dpd drugproduct", "test_trace_recall_to_lots_and_registry; " + LIVE, ""),
    "drug_get_ingredients": ("supported", "canada call dpd activeingredient", LIVE, ""),
    "drug_get_routes": ("merged", "canada call dpd route", "", "fixture recorded"),
    "drug_get_schedule": ("merged", "canada call dpd schedule", "", "fixture recorded"),
    "drug_get_therapeutic_class": ("merged", "canada call dpd therapeuticclass", "", "fixture recorded"),
    "drug_get_status": ("merged", "canada call dpd status", "", "fixture recorded"),
    "drug_search": ("unavailable", "", "", "brandname query timed out on 2026-12-16; DIN lookup works"),
    "drug_search_companies": ("pending", "", "", "company resource answers by id only"),
    "nutrient_get_nutrient_amounts": ("supported", "canada call cnf nutrientamount", LIVE, ""),
    "nutrient_get_food_details": ("merged", "canada call cnf food id=<code>", "", "fixture recorded"),
    "nutrient_search_foods": ("merged", "canada call cnf food", "", "local filter on the food list"),
    "nutrient_list_nutrients": ("merged", "canada call cnf nutrientname", "", ""),
    "nutrient_get_serving_sizes": ("unavailable", "", "", "servingsize disconnected without a response on 2026-12-16"),
    "nutrient_list_food_groups": ("unavailable", "", "", "foodgroup returned an empty list on 2026-12-16"),
    "nutrient_search_by_food_group": ("unavailable", "", "", "depends on foodgroup"),
    "nutrient_compare_foods": ("pending", "", "", "local join of two nutrientamount calls not written"),
    "parl_get_votes": ("supported", "canada call parl votes", LIVE, "paged"),
    "parl_search_bills": ("merged", "canada call parl bills", "", ""),
    "parl_get_bill_details": ("merged", "canada call parl bills/<session>/<number>", "", ""),
    "parl_get_politicians": ("merged", "canada call parl politicians", "", ""),
    "parl_get_ballots": ("merged", "canada call parl votes/ballots", "", ""),
    "parl_get_voting_record": ("merged", "canada call parl votes/ballots politician=<slug>", "", ""),
    "parl_get_debates": ("merged", "canada call parl debates", "", ""),
    "parl_search_by_riding": ("pending", "", "", "riding filter not verified"),
    "parl_get_party_members": ("pending", "", "", "party filter not verified"),
    "parl_search_hansard": ("pending", "", "", "full-text search parameter not verified"),
    "bc_query_features": ("supported", "canada call wfs <typeName>", LIVE, "paged by startIndex"),
    "bc_get_active_fires": ("supported", "canada call wfs pub:WHSE_LAND_AND_NATURAL_RESOURCE.PROT_CURRENT_FIRE_PNTS_SP", LIVE, ""),
    "ns_query_dataset": ("supported", "canada call socrata <id>", LIVE, "tabular datasets only; non-tabular returns 403"),
    "wx_get_collection_items": ("supported", "canada call geomet <collection>", LIVE, "paged by next link"),
    "wx_get_climate_daily": ("supported", "canada call geomet climate-daily", LIVE, ""),
    "wx_list_collections": ("merged", "GeoMet /collections", "", ""),
}
WX = {"wx_get_climate_monthly": "climate-monthly", "wx_get_climate_normals": "climate-normals",
      "wx_get_aqhi": "aqhi-observations-realtime", "wx_get_aqhi_forecast": "aqhi-forecasts-realtime",
      "wx_get_current_conditions": "citypageweather-realtime", "wx_get_weather_alerts": "weather-alerts",
      "wx_search_stations": "climate-stations", "wx_get_water_levels": "hydrometric-realtime",
      "wx_get_water_flow": "hydrometric-realtime", "wx_get_daily_mean_water": "hydrometric-daily-mean",
      "wx_search_hydro_stations": "hydrometric-stations", "wx_get_marine_forecast": "marineweather-realtime",
      "wx_get_hurricane_tracks": "hurricanes-track-realtime", "wx_get_thunderstorm_outlook": "thunderstorm_outlook",
      "wx_get_climate_projections": "climate:cmip5:projected:annual:anomaly", "wx_get_climate_trends": "ahccd-trends",
      "wx_get_historical_extremes": "ltce-temperature", "wx_get_drought_index": "climate:spei-3:historical"}
for op, coll in WX.items():
    RULES[op] = ("merged", f"canada call geomet {coll}", "", "collection listed on 2026-12-16")


def inventory():
    text = (ROOT / "DESIGN.md").read_text("utf-8").split("## Appendix", 1)[1]
    out = []
    for m in re.finditer(r"### (\w+) \((\d+)\)\n\n(.+?)\n", text):
        ops = re.findall(r"`(\w+)`", m[3])
        if len(ops) != int(m[2]):
            raise SystemExit(f"{m[1]}: appendix says {m[2]}, lists {len(ops)}")
        out += [(m[1], op) for op in ops]
    return out


def classify(family, op):
    if op in RULES:
        return RULES[op]
    prefix, _, rest = op.partition("_")
    if family == "ckan" and op.startswith("ckan_"):
        rest, prefix = op[5:], "ckan"
    portal = CKAN_PORTAL.get(prefix) or CKAN_PORTAL.get(family if family != "british_columbia" else "bc")
    if family == "saskatchewan":
        return ("unavailable", "", "", "data.gov.sk.ca did not resolve on 2026-12-16")
    if portal and rest in CKAN_GENERIC:
        checked = (portal, rest) in CKAN_LIVE
        return ("supported" if checked else "merged", f"canada call ckan {CKAN_GENERIC[rest]} --portal {portal}",
                LIVE if checked else "", "")
    if family in ("manitoba", "new_brunswick", "york_region"):
        return ("pending", "", "", "ArcGIS or Socrata host not yet reviewed")
    return ("pending", "", "", "specialised dataset or derivation not mapped")


if __name__ == "__main__":
    rows = [(f, op, *classify(f, op)) for f, op in inventory()]
    with open(ROOT / "ledger.csv", "w", newline="", encoding="utf-8") as fh:
        w = csv.writer(fh, lineterminator="\n")
        w.writerow(["family", "operation", "state", "target", "test", "note"])
        w.writerows(rows)
    counts = {}
    for r in rows:
        counts[r[2]] = counts.get(r[2], 0) + 1
    print(len(rows), "operations:", ", ".join(f"{k} {v}" for k, v in sorted(counts.items(), key=lambda kv: -kv[1])))
    if "--check" in sys.argv and len(rows) != 295:
        sys.exit("ledger does not cover the 295 pinned operations")
