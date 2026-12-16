import json
import random

import httpx
import numpy as np
import pytest

from canada_data import Recall
from canada_data.graph import Incidence
from canada_data.health import affected_products, authorization, lots, notice_id, scope_assertions
from conftest import FIX

LOTS = ["lot:02510375/XQ3025001A", "lot:02510375/XQ3025004A"]


def test_affected_products_table_parses_din_and_two_lots():
    rows = affected_products((FIX / "recall_81816.html").read_text("utf-8"))
    assert len(rows) == 1 and rows[0]["Market Authorization"] == "DIN 02510375"
    assert lots(rows[0]["Lot"]) == ["XQ3025001A", "XQ3025004A"]
    assert authorization("DIN 02510375") == "din:02510375" and notice_id("ra81816") == ("RA-81816", 81816)


def test_trace_recall_to_lots_and_registry(make_session, fake):
    s = make_session()
    t = s.trace(Recall("RA-81816"), via=["scope", "registered_product"], depth=2)
    assert t.entities("lot:") == LOTS
    assert t.entities("dpd:") == ["dpd:99960"]
    assert sum(a["type"] == "scope" for a in t.assertions) == 2
    reg = next(a for a in t.assertions if a["type"] == "registered_product")
    assert reg["attrs"]["brand_name"] == "AURO-CANAGLIFLOZIN" and reg["evidence"][0]["locator"] == "$[0]"
    # both scope rows cite the same table row of the same notice blob
    ev = [a["evidence"][0] for a in t.assertions if a["type"] == "scope"]
    assert {e["blob"] for e in ev} == {ev[0]["blob"]} and {e["locator"].split(",")[0] for e in ev} == {"affected-products row 1"}
    assert "recalls-rappels.canada.ca" in t.evidence()


def test_reload_is_idempotent_and_offline_trace_uses_store(make_session, fake):
    s = make_session()
    s.trace(Recall("RA-81816"))
    n = fake.count()
    s.load_recall("RA-81816")
    assert s.store.q("select count(*) from assertion")[0][0] == 3
    off = make_session("offline")
    assert off.trace(Recall("RA-81816")).entities("lot:") == LOTS and fake.count() == n


def test_negative_fixture_other_row_lot_never_joins(make_session, fake):
    html = (FIX / "recall_81816.html").read_text("utf-8")
    extra = ('<tr class="even"><td data-label="Brand"><p>Product B</p></td><td><p>Product B</p></td>'
             '<td><p>DIN 09999999</p></td><td><p>Tablet</p></td><td><p>B 10mg</p></td><td><p>LOTC</p></td></tr>')
    html = html.replace("</tbody>", extra + "</tbody>", 1)
    fake.routes["https://recalls-rappels.canada.ca/en/alert-recall/auro-canagliflozin"] = \
        lambda req: httpx.Response(200, content=html.encode(), headers={"content-type": "text/html"})
    s = make_session()
    s.load_recall("RA-81816")
    t = s.trace("din:02510375", via=["scope"], depth=1)
    assert t.entities("lot:") == LOTS
    # a join on the notice alone would wrongly include LOTC
    by_notice = s.trace(Recall("RA-81816"), via=["scope"], depth=1).entities("lot:")
    assert "lot:09999999/LOTC" in by_notice and len(by_notice) == 3


def test_changed_payload_supersedes_and_keeps_history(make_session, fake):
    s = make_session()
    v1 = s.load_product("02510375")[0]
    changed = json.loads((FIX / "dpd_drugproduct_02510375.json").read_text())
    changed[0]["last_update_date"] = "2026-12-01"
    fake.routes["https://health-products.canada.ca/api/drug/drugproduct/"] = lambda r: httpx.Response(200, json=changed)
    s.store.db.execute("delete from response")  # force a refetch
    v2 = s.load_product("02510375")[0]
    assert v1 != v2
    assert s.store.q("select superseded_by from assertion where version=?", v1)[0][0] == v2
    assert s.graph.touching("din:02510375", ["registered_product"]) == [v2]


def test_scope_rows_without_lots_record_unknown_coverage():
    out = scope_assertions("RA-1", [{"Market Authorization": "NPN 80012345", "Lot": ""},
                                     {"Market Authorization": "DIN 00012345", "Lot": "All lots"}])
    assert [o[2]["lot_coverage"] for o in out] == ["unknown", "all"]
    assert out[0][1] == [("notice", "recall:RA-1"), ("product", "npn:80012345")]


def test_role_multiplicity_is_enforced(make_session):
    s = make_session()
    ev = {"blob": "x", "url": "u", "locator": "l", "retrieved_at": 0, "method": "m"}
    with pytest.raises(ValueError):
        s.graph.assert_("scope", "k", [("notice", "recall:RA-1")], {}, ev)
    with pytest.raises(ValueError):
        s.graph.assert_("scope", "k", [("notice", "a"), ("product", "b"), ("lot", "c"), ("lot", "d")], {}, ev)


def test_hub_is_reported_and_not_expanded(make_session):
    s = make_session()
    ev = {"blob": "x", "url": "u", "locator": "l", "retrieved_at": 0, "method": "m"}
    for i in range(30):
        s.graph.assert_("scope", f"k{i}", [("notice", "recall:HUB"), ("product", f"din:{i}")], {}, ev)
    s.graph.assert_("scope", "x", [("notice", "recall:SMALL"), ("product", "din:0")], {}, ev)
    blocked = set()
    out, _ = s.graph.trace("din:0", ["scope"], depth=2, max_degree=10, blocked=blocked)
    assert blocked == {"recall:HUB"} and len(out) == 2  # din:0's own two assertions, no expansion through the hub
    out, _ = s.graph.trace("recall:HUB", ["scope"], depth=1, max_degree=10)
    assert len(out) == 30  # the start entity is always expanded


def test_incidence_two_hop_matches_sql(make_session):
    s = make_session()
    rng = random.Random(7)
    ev = {"blob": "x", "url": "u", "locator": "l", "retrieved_at": 0, "method": "m"}
    for i in range(300):
        s.graph.assert_("scope", f"k{i}", [("notice", f"recall:{rng.randrange(40)}"), ("product", f"din:{rng.randrange(60)}"),
                                           ("lot", f"lot:{rng.randrange(80)}")], {}, ev)
    rows = s.store.q("select a.rowid, p.entity, p.role from participant p join assertion a on a.version=p.version")
    ents = {e: i for i, e in enumerate(sorted({r[1] for r in rows}))}
    inc = Incidence(np.array([r[0] - 1 for r in rows]), np.array([ents[r[1]] for r in rows]),
                    np.array([("notice", "product", "lot").index(r[2]) for r in rows], np.uint8), len(ents))
    rid = {v: r for r, v in s.store.q("select rowid, version from assertion")}
    for e in ["din:3", "recall:5", "lot:11"]:
        sql = {rid[a["version"]] - 1 for a in s.graph.trace(e, ["scope"], depth=2)[0]}
        assert set(inc.two_hop_edges(ents[e]).tolist()) == sql
    E, V, M = len(inc.edge_ptr) - 1, len(ents), len(rows)
    assert inc.nbytes == 8 * (E + V + 2) + 9 * M
