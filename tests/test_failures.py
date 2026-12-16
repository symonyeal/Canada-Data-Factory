import json

import httpx
import pytest

from canada_data import FX, Unavailable
from canada_data import cli, protocols
from canada_data.protocols import PagingError, paginate
from canada_data.transport import Transport


def mock(handler, **kw):
    return Transport(client=httpx.Client(transport=httpx.MockTransport(handler)), **kw)


def test_retry_after_429_then_success(monkeypatch):
    import canada_data.transport as T
    monkeypatch.setattr(T.time, "sleep", lambda s: None)
    n = []

    def h(req):
        n.append(1)
        return httpx.Response(429, headers={"retry-after": "1"}) if len(n) < 3 else httpx.Response(200, content=b"ok")
    t = mock(h)
    assert t.get("https://www.bankofcanada.ca/valet/x").body == b"ok" and t.retries == 2 and t.requests == 3


def test_409_during_statcan_update_exhausts_to_unavailable(monkeypatch):
    import canada_data.transport as T
    monkeypatch.setattr(T.time, "sleep", lambda s: None)
    t = mock(lambda r: httpx.Response(409))
    with pytest.raises(Unavailable, match="HTTP 409 after 3 attempts"):
        t.get("https://www150.statcan.gc.ca/t1/wds/rest/getCubeMetadata")


def test_timeout_and_certificate_failure_are_unavailable(monkeypatch):
    import canada_data.transport as T
    monkeypatch.setattr(T.time, "sleep", lambda s: None)

    def timeout(req):
        raise httpx.ReadTimeout("slow", request=req)

    def cert(req):
        raise httpx.ConnectError("[SSL: CERTIFICATE_VERIFY_FAILED]", request=req)
    for h in (timeout, cert):
        with pytest.raises(Unavailable):
            mock(h).get("https://api.weather.gc.ca/collections")


def test_unreviewed_host_and_plain_http_are_refused():
    t = mock(lambda r: httpx.Response(200))
    for url in ("https://example.com/x", "http://www.bankofcanada.ca/valet/x"):
        with pytest.raises(Unavailable, match="not a reviewed free source"):
            t.get(url)
    assert t.requests == 0


def test_redirect_to_unreviewed_host_is_refused():
    t = mock(lambda r: httpx.Response(302, headers={"location": "https://tracker.example.net/x"}))
    with pytest.raises(Unavailable, match="tracker.example.net"):
        t.get("https://recalls-rappels.canada.ca/en/node/1")


def test_byte_budget_stops_transfer():
    t = mock(lambda r: httpx.Response(200, content=b"x" * 5000), budget=1000)
    with pytest.raises(Unavailable, match="budget"):
        t.get("https://www.bankofcanada.ca/valet/x")


def test_malformed_source_response_commits_nothing(make_session, fake):
    fake.routes["https://www.bankofcanada.ca/valet/observations/"] = lambda r: httpx.Response(
        200, json={"seriesDetail": {"OTHER": {}}, "observations": []})
    s = make_session()
    with pytest.raises(Exception, match="returned series"):
        s.fetch(FX(["FXUSDCAD"], "2024-01-03", "2024-01-04"))
    assert s.store.q("select count(*) from partition")[0][0] == 0


def test_paginate_detects_repeated_cursor_and_duplicate_page():
    pages = {"a": ([1, 2], "b"), "b": ([3], "a")}
    with pytest.raises(PagingError, match="repeated cursor"):
        paginate(lambda u: u, "a", lambda doc, u: pages[doc])
    pages = {"a": ([1, 2], "b"), "b": ([1, 2], "c"), "c": ([], None)}
    with pytest.raises(PagingError, match="duplicate page"):
        paginate(lambda u: u, "a", lambda doc, u: pages[doc])
    items, complete = paginate(lambda u: u, "a", lambda doc, u: {"a": ([1, 2], "b"), "b": ([3], None)}[doc])
    assert items == [1, 2, 3] and complete
    items, complete = paginate(lambda u: u, "a", lambda doc, u: {"a": ([1, 2], "b"), "b": ([3], None)}[doc], cap=2)
    assert items == [1, 2] and not complete


def test_arcgis_and_ckan_paging_urls():
    p = protocols.arcgis_parse(2)
    u = protocols.arcgis_url("https://x/arcgis/rest/services/a/FeatureServer/0", count=2)
    items, nxt = p({"features": [1, 2], "exceededTransferLimit": True}, u)
    assert "resultOffset=2" in nxt
    assert p({"features": [3]}, nxt)[1] is None
    with pytest.raises(ValueError):
        p({"error": {"code": 400}}, u)
    u = protocols.ckan_url("ontario", "package_search", q="x", rows=2, start=0)
    assert u.startswith("https://data.ontario.ca/api/3/action/package_search?")
    parse = protocols.ckan_search_parse(2)
    assert "start=2" in parse({"success": True, "result": {"count": 3, "results": [1, 2]}}, u)[1]
    with pytest.raises(ValueError):
        protocols.ckan_url("atlantis", "package_search")


def test_cli_exit_codes(tmp_path, capsys):
    home = str(tmp_path / "cli")
    assert cli.main(["--home", home, "fetch", "boc.valet", "--series", "FXUSDCAD", "--from", "2024-02-01", "--to", "2024-01-01"]) == 2
    assert cli.main(["--home", home, "--policy", "offline", "fetch", "boc.valet", "--series", "FXUSDCAD",
                     "--from", "2024-01-03", "--to", "2024-01-04"]) == 3
    err = capsys.readouterr().err
    assert "Incomplete" in err and "2024-01-03" in err
    assert cli.main(["--home", home, "replay", "nothing"]) == 2
    assert cli.main(["search", "taux de change", "--lang", "fr"]) == 0
    out = json.loads(capsys.readouterr().out)
    assert out[0]["id"] == "boc.valet" and out[0]["title"].startswith("Séries Valet")
