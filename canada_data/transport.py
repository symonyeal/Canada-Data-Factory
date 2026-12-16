"""HTTP access shared by every adapter.

One connection pool per session. Limits: 8 requests in flight, 2 per host, 3 attempts for safe reads with jittered
backoff that honours Retry-After, and a byte budget per session. Equal requests in flight are coalesced, so N
concurrent callers cause one transfer. Redirects are followed only to registry hosts. Certificates are verified
against the operating-system trust store (corporate proxies on Windows sign with roots Python's bundle lacks).
"""
import hashlib
import json
import random
import ssl
import threading
import time
from collections import defaultdict
from concurrent.futures import Future
from dataclasses import dataclass
from urllib.parse import urljoin, urlsplit

from . import registry

UA = {"User-Agent": "CanadaAtlas/0.2 (local research library; public data)"}
RETRY = {408, 409, 425, 429, 500, 502, 503, 504}


class Unavailable(Exception):
    """The source could not supply the request within policy (refused host, budget, repeated failure)."""


@dataclass(frozen=True)
class Response:
    url: str
    status: int
    body: bytes
    content_type: str
    fetched_at: float
    attempts: int
    location: str = ""

    @property
    def sha256(self):
        return hashlib.sha256(self.body).hexdigest()

    def json(self, **kw):
        return json.loads(self.body, **kw)


class Transport:
    def __init__(self, budget=100 * 2**20, total=8, per_host=2, attempts=3, deadline=60.0, client=None):
        import httpx  # imported here so offline replay and catalogue search start faster
        import truststore
        self._errors = (httpx.TimeoutException, httpx.TransportError)
        self.client = client or httpx.Client(
            verify=truststore.SSLContext(ssl.PROTOCOL_TLS_CLIENT), timeout=deadline, headers=UA,
            follow_redirects=False, limits=httpx.Limits(max_connections=total))
        self.total = threading.BoundedSemaphore(total)
        self.host = defaultdict(lambda: threading.BoundedSemaphore(per_host))
        self.attempts, self.budget = attempts, budget
        self.requests = self.bytes = self.retries = 0
        self._lock = threading.Lock()
        self._inflight: dict[tuple, Future] = {}
        self.allowed = registry.allowed_hosts()

    def close(self):
        self.client.close()

    def request(self, method, url, payload=None):
        """Body of a successful response; identical concurrent calls share one transfer."""
        key = (method, url, json.dumps(payload, sort_keys=True))
        with self._lock:
            fut = self._inflight.get(key)
            owner = fut is None
            if owner:
                fut = self._inflight[key] = Future()
        if not owner:
            return fut.result()
        try:
            fut.set_result(self._send(method, url, payload))
        except BaseException as e:
            fut.set_exception(e)
        finally:
            with self._lock:
                del self._inflight[key]
        return fut.result()

    def get(self, url):
        return self.request("GET", url)

    def post(self, url, payload):
        """WDS read methods are POST; they are read-only and so safe to retry."""
        return self.request("POST", url, payload)

    def _check(self, url):
        host = urlsplit(url).hostname
        if urlsplit(url).scheme != "https" or host not in self.allowed:
            raise Unavailable(f"host {host!r} is not a reviewed free source")
        return host

    def _send(self, method, url, payload):
        for _ in range(5):
            host = self._check(url)
            r = self._attempt(method, url, payload, host)
            if r.status in (301, 302, 303, 307, 308):
                url = urljoin(url, r.location)
                method, payload = ("GET", None) if r.status == 303 else (method, payload)
                continue
            return r
        raise Unavailable(f"too many redirects from {url}")

    def _attempt(self, method, url, payload, host):
        last = None
        for k in range(1, self.attempts + 1):
            wait = 0.0
            with self.total, self.host[host]:
                try:
                    with self.client.stream(method, url, json=payload) as r:
                        with self._lock:
                            self.requests += 1
                        if r.status_code in (301, 302, 303, 307, 308):
                            return Response(url, r.status_code, b"", "", time.time(), k, r.headers.get("location", ""))
                        if r.status_code in RETRY:
                            last = f"HTTP {r.status_code}"
                            wait = _retry_after(r.headers.get("retry-after"))
                        else:
                            chunks, n = [], 0
                            for c in r.iter_bytes():
                                n += len(c)
                                with self._lock:
                                    self.bytes += len(c)
                                    over = self.bytes > self.budget
                                if over:
                                    raise Unavailable(f"session transfer budget {self.budget} bytes exceeded")
                                chunks.append(c)
                            if r.status_code >= 400:
                                raise Unavailable(f"HTTP {r.status_code} from {host}")
                            return Response(url, r.status_code, b"".join(chunks),
                                            r.headers.get("content-type", ""), time.time(), k)
                except self._errors as e:
                    last = f"{type(e).__name__}: {e}"
            if k < self.attempts:
                with self._lock:
                    self.retries += 1
                time.sleep(min(30.0, wait or (0.5 * 2 ** (k - 1)) * (1 + random.random())))
        raise Unavailable(f"{host}: {last} after {self.attempts} attempts")


def _retry_after(value):
    try:
        return min(30.0, float(value))
    except (TypeError, ValueError):
        return 0.0
