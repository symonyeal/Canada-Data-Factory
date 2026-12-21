import json
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pytest

from canada_data import FX, Incomplete, IntegrityError, InvalidRequest, Vectors
from canada_data.series import valet_parse, wds_parse
from canada_data.store import uncovered
from conftest import FIX

FOUR = [("FXEURCAD", "2024-01-03", "1.4577", None), ("FXEURCAD", "2024-01-04", "1.4623", None),
        ("FXUSDCAD", "2024-01-03", "1.3356", None), ("FXUSDCAD", "2024-01-04", "1.3354", None)]


def test_recorded_valet_fixture_parses_to_four_exact_cells():
    rows, meta = valet_parse((FIX / "valet_fx_2024-01-03_04.json").read_bytes(), ["FXUSDCAD", "FXEURCAD"],
                             "2024-01-03", "2024-01-04")
    assert sorted(rows) == FOUR
    assert meta["FXUSDCAD"]["unit"] == "Canadian dollars per US dollar"


def test_cold_request_then_fresh_second_process_sends_nothing(make_session, fake, tmp_path):
    a = make_session()
    r = a.fetch(FX(["FXUSDCAD", "FXEURCAD"], "2024-01-03", "2024-01-04"))
    assert r.rows() == FOUR and fake.count() == 1
    b = make_session()  # a second session over the same store stands in for a fresh process
    r2 = b.fetch(FX(["FXEURCAD", "FXUSDCAD"], "2024-01-03", "2024-01-04"))
    assert r2.rows() == FOUR and fake.count() == 1 and r2.decision == "local"


def test_twenty_concurrent_callers_cause_one_request(make_session, fake):
    fake.delay = 0.2
    s = make_session()
    with ThreadPoolExecutor(20) as pool:
        out = list(pool.map(lambda _: s.fetch(FX(["FXUSDCAD", "FXEURCAD"], "2024-01-03", "2024-01-04")).rows(), range(20)))
    assert all(o == FOUR for o in out)
    assert fake.count() == 1 and s.http.retries == 0


def test_two_sessions_on_one_store_coordinate_through_the_lease(make_session, fake):
    fake.delay = 0.2
    a, b = make_session(), make_session()
    with ThreadPoolExecutor(2) as pool:
        out = list(pool.map(lambda s: s.fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04")).rows(), [a, b]))
    assert out[0] == out[1] and fake.count() == 1


def test_batch_merges_compatible_requests_and_projects_each(make_session, fake):
    s = make_session()
    usd, eur = s.fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"), FX(["FXEURCAD"], "2024-01-03", "2024-01-04"))
    assert fake.count() == 1 and "FXEURCAD,FXUSDCAD" in fake.calls[0]
    assert [r[0] for r in usd.rows()] == ["FXUSDCAD"] * 2 and [r[0] for r in eur.rows()] == ["FXEURCAD"] * 2
    s.fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"))
    assert fake.count() == 1


def test_missing_series_fetched_alone(make_session, fake):
    s = make_session()
    s.fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"))
    r = s.fetch(FX(["FXUSDCAD", "FXEURCAD"], "2024-01-03", "2024-01-04"))
    assert fake.count() == 2 and "/FXEURCAD/" in fake.calls[1] and r.rows() == FOUR


def test_overlap_fetches_only_the_uncovered_interval(make_session, fake):
    s = make_session()
    s.fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"))
    r = s.fetch(FX(["FXUSDCAD"], "2024-01-01", "2024-01-10"))
    assert "start_date=2024-01-01&end_date=2024-01-02" in fake.calls[1]
    assert "start_date=2024-01-05&end_date=2024-01-10" in fake.calls[2]
    assert fake.count() == 3 and [x[1] for x in r.rows()] == ["2024-01-03", "2024-01-04", "2024-01-05",
                                                              "2024-01-08", "2024-01-09", "2024-01-10"]


def test_offline_miss_names_the_interval_and_sends_nothing(make_session, fake):
    s = make_session("offline")
    with pytest.raises(Incomplete) as e:
        s.fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"))
    assert e.value.missing == [(("FXUSDCAD",), "2024-01-03", "2024-01-04")] and fake.count() == 0


def test_expired_offline_needs_allow_stale(make_session, fake, monkeypatch):
    make_session().fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"))
    import canada_data.session as S
    monkeypatch.setattr(S.time, "time", lambda: 4e9)  # far future: everything stored is stale
    assert make_session("allow_stale").fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04")).requests == 0
    assert fake.count() == 1


def test_pin_replay_and_revision(make_session, fake, monkeypatch):
    s = make_session()
    r = s.fetch(FX(["FXUSDCAD", "FXEURCAD"], "2024-01-03", "2024-01-04"))
    s.pin("january-rates", r)
    fake.valet["FXUSDCAD"]["2024-01-04"] = "1.3399"  # publisher revision
    import canada_data.session as S
    real = S.time.time
    monkeypatch.setattr(S.time, "time", lambda: real() + 3 * 86400)
    d = s.diff("january-rates")
    assert d["changed"] == [(("FXUSDCAD", "2024-01-04"), "1.3354", "1.3399")] and not d["added"] and not d["removed"]
    assert s.replay("january-rates").rows() == FOUR  # old pin still reproduces old values
    rev = s.revisions("boc.valet")
    assert [(x[1], x[2], x[3], x[4]) for x in rev] == [("FXUSDCAD", "2024-01-04", "1.3354", "1.3399")]


def test_replay_is_offline_and_detects_tampering(make_session, fake):
    s = make_session()
    s.pin("p", s.fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04")))
    off = make_session("offline")
    n = fake.count()
    assert off.replay("p").rows() == [("FXUSDCAD", "2024-01-03", "1.3356", None), ("FXUSDCAD", "2024-01-04", "1.3354", None)]
    assert fake.count() == n
    path = off.store.root / off.store.q("select path from partition")[0][0]
    path.write_bytes(path.read_bytes()[:-8] + b"tampered")
    with pytest.raises(IntegrityError):
        off.replay("p")


def test_interrupted_write_keeps_previous_state(make_session, fake, monkeypatch):
    s = make_session()
    s.fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"))
    before = s.store.q("select count(*) from partition")[0][0]
    real = s.store.write_partition
    monkeypatch.setattr(s.store, "write_partition", lambda *a, **k: real(*a, **k, fail_before_commit=True))
    with pytest.raises(OSError):
        s.fetch(FX(["FXEURCAD"], "2024-01-03", "2024-01-04"))
    assert s.store.q("select count(*) from partition")[0][0] == before
    assert s.store.q("select count(*) from coverage where series='FXEURCAD'")[0][0] == 0
    assert make_session("offline").fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04")).table.num_rows == 2
    assert s.store.gc() > 0  # the orphaned file is collected


def test_invalid_requests_fail_before_io(make_session, fake):
    s = make_session()
    for bad in (FX([], "2024-01-03", "2024-01-04"), FX(["FXUSDCAD"], "2024-01-05", "2024-01-04"),
                FX(["FXUSDCAD"], "2024-13-01", "2024-01-04"), Vectors(["vX"], "2024-01-01", "2024-02-01")):
        with pytest.raises(InvalidRequest):
            s.fetch(bad)
    assert fake.count() == 0


def test_explain_is_offline_and_shows_one_merged_request(make_session, fake):
    p = make_session().explain(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"), FX(["FXEURCAD"], "2024-01-03", "2024-01-04"))
    assert p["estimated_requests"] == 1 and p["remote"][0]["series"] == ("FXEURCAD", "FXUSDCAD") and fake.count() == 0


def test_csv_export_carries_manifest(make_session, fake, tmp_path):
    r = make_session().fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"))
    r.to_csv(tmp_path / "usd.csv")
    m = json.loads((tmp_path / "usd.manifest.json").read_text())
    assert m["rows"] == 2 and m["evidence"][0]["url"].startswith("https://www.bankofcanada.ca/valet/")
    assert (tmp_path / "usd.csv").read_text().splitlines()[0] == '"series","ref_date","value","status"'


def test_wds_values_are_requantized_exactly_and_suppression_kept():
    body = json.dumps([{"status": "SUCCESS", "object": {"vectorId": 1, "productId": 17100009, "coordinate": "1",
                       "vectorDataPoint": [
                           {"refPer": "2025-01-01", "value": 4.1435888E7, "decimals": 0, "statusCode": 0, "symbolCode": 0},
                           {"refPer": "2025-04-01", "value": 0.1 + 0.2, "decimals": 1, "statusCode": 0, "symbolCode": 0},
                           {"refPer": "2025-07-01", "value": None, "decimals": 0, "statusCode": 3, "symbolCode": 0}]}}])
    rows, _ = wds_parse(body.encode(), ["v1"], "2025-01-01", "2025-12-31")
    assert rows == [("v1", "2025-01-01", "41435888", None), ("v1", "2025-04-01", "0.3", None),
                    ("v1", "2025-07-01", None, "statusCode=3")]


def test_recorded_wds_fixture_parses():
    rows, meta = wds_parse((FIX / "wds_vector1_latest3.json").read_bytes(), ["v1"], "2000-01-01", "2100-01-01")
    assert len(rows) == 3 and all(r[2].isdigit() for r in rows) and meta["v1"]["productId"] == 17100009


def test_user_tables(make_session, fake):
    import pyarrow as pa
    s = make_session()
    with pytest.raises(InvalidRequest):
        s.import_table("bad name", pa.table({"a": [1]}))
    s.import_table("prices", pa.table({"item": ["a", "b"], "cad": [1.5, 2.0]}))
    assert s.tables()[0][:2] == ("prices", 2)
    con = s.sql()
    assert con.execute("select sum(cad) from prices").fetchone()[0] == 3.5
    assert [r[0] for r in con.execute("describe prices").fetchall()] == ["item", "cad"]
    s.drop_table("prices")
    assert s.tables() == [] and s.store.gc() > 0


def test_uncovered_interval_arithmetic():
    from datetime import date as d
    have = [(d(2024, 1, 3), d(2024, 1, 4)), (d(2024, 1, 4), d(2024, 1, 6)), (d(2024, 1, 9), d(2024, 1, 9))]
    assert uncovered(d(2024, 1, 1), d(2024, 1, 10), have) == [
        (d(2024, 1, 1), d(2024, 1, 2)), (d(2024, 1, 7), d(2024, 1, 8)), (d(2024, 1, 10), d(2024, 1, 10))]
    assert uncovered(d(2024, 1, 3), d(2024, 1, 6), have) == []
    assert uncovered(d(2024, 1, 3), d(2024, 1, 3), []) == [(d(2024, 1, 3), d(2024, 1, 3))]
