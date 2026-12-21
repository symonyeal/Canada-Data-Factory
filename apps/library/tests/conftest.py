import json
import sys
import threading
import time
from datetime import date, timedelta
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

import httpx
import pytest

ROOT = Path(__file__).parents[1]
sys.path.insert(0, str(ROOT))
FIX = ROOT / "tests" / "fixtures"

from canada_data import Session  # noqa: E402
from canada_data.transport import Transport  # noqa: E402


class Fake:
    """Serves recorded fixtures and a synthetic Valet; counts requests by URL."""

    def __init__(self):
        self.calls = []
        self.lock = threading.Lock()
        self.valet = {"FXUSDCAD": {"2024-01-03": "1.3356", "2024-01-04": "1.3354"},
                      "FXEURCAD": {"2024-01-03": "1.4577", "2024-01-04": "1.4623"}}
        for d in range(5, 32):
            day = date(2024, 1, d)
            if day.weekday() < 5:
                self.valet["FXUSDCAD"][day.isoformat()] = f"1.34{d:02d}"
                self.valet["FXEURCAD"][day.isoformat()] = f"1.46{d:02d}"
        self.routes = {}
        self.delay = 0.0

    def handler(self, request):
        url = str(request.url)
        with self.lock:
            self.calls.append(url)
        if self.delay:
            time.sleep(self.delay)
        for prefix, fn in self.routes.items():
            if url.startswith(prefix):
                return fn(request)
        u = urlsplit(url)
        if u.path.startswith("/valet/observations/"):
            series = u.path.split("/")[3].split(",")
            q = parse_qs(u.query)
            a, b = q["start_date"][0], q["end_date"][0]
            days = sorted({d for s in series for d in self.valet.get(s, {}) if a <= d <= b})
            body = {"seriesDetail": {s: {"label": s, "metadata": {"unit": "CAD"}} for s in series},
                    "observations": [{"d": d, **{s: {"v": self.valet[s][d]} for s in series if d in self.valet.get(s, {})}}
                                     for d in days]}
            return httpx.Response(200, json=body)
        if u.path == "/en/node/81816":
            return httpx.Response(302, headers={"location": "/en/alert-recall/auro-canagliflozin"})
        if u.path == "/en/alert-recall/auro-canagliflozin":
            return httpx.Response(200, content=(FIX / "recall_81816.html").read_bytes(), headers={"content-type": "text/html"})
        if u.path == "/api/drug/drugproduct/":
            return httpx.Response(200, content=(FIX / "dpd_drugproduct_02510375.json").read_bytes()
                                  if "din=02510375" in url else b"[]")
        return httpx.Response(404)

    def count(self, prefix=""):
        return sum(1 for c in self.calls if c.startswith(prefix))


@pytest.fixture
def fake():
    return Fake()


@pytest.fixture
def make_session(tmp_path, fake):
    sessions = []

    def make(policy="prefer_fresh", root=None, **kw):
        t = Transport(client=httpx.Client(transport=httpx.MockTransport(fake.handler)), **kw)
        s = Session(root or tmp_path / "store", policy, transport=t)
        sessions.append(s)
        return s
    yield make
    for s in sessions:
        try:
            s.close()
        except Exception:
            pass


def days(a, n):
    return [(date.fromisoformat(a) + timedelta(i)).isoformat() for i in range(n)]
