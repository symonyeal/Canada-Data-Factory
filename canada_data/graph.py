"""Typed hypergraph of source assertions, stored as relational rows in the manifest.

An assertion is one statement with named participants (a hyperedge). Its fact key comes from the type and the
source's natural key; its version id hashes the fact key, payload and rule version, so reloading identical evidence
is idempotent and a changed payload supersedes the previous version without deleting it.

Entities are namespaced strings: recall:RA-81816, din:02510375, lot:02510375/XQ3025001A, dpd:99960. A lot is
namespaced by its market authorization because lot codes are only unique within a manufacturer's product.
"""
import hashlib
import json
import time

import numpy as np

RULE = "1"
TYPES = {
    # type: {role: (min, max)}
    "scope": {"notice": (1, 1), "product": (1, 1), "lot": (0, 1)},
    "registered_product": {"product": (1, 1), "drug_code": (1, 1)},
}

SCHEMA = """
create table if not exists assertion(version text primary key, fact_key text, type text, attrs text,
    recorded_at real, superseded_by text);
create index if not exists assertion_fact on assertion(fact_key);
create table if not exists participant(version text, role text, ordinal integer, entity text,
    primary key(version, role, ordinal));
create index if not exists participant_entity on participant(entity, version);
create table if not exists evidence(version text, blob text, url text, locator text, retrieved_at real, method text);
"""


class Graph:
    def __init__(self, store):
        self.s = store
        with store.lock:
            store.db.executescript(SCHEMA)

    def assert_(self, type_, fact_key, participants, attrs, evidence):
        """Record an assertion version; returns its version id.

        participants : [(role, entity)], ordinals follow list order within a role.
        evidence : dict(blob, url, locator, retrieved_at, method).
        """
        spec = TYPES[type_]
        counts = {r: sum(1 for x, _ in participants if x == r) for r in spec}
        bad = [r for r, (lo, hi) in spec.items() if not lo <= counts[r] <= hi]
        bad += [r for r, _ in participants if r not in spec]
        if bad:
            raise ValueError(f"{type_} assertion {fact_key} violates role multiplicity: {bad}")
        payload = json.dumps([type_, fact_key, sorted(participants), attrs, RULE], sort_keys=True)
        version = hashlib.sha256(payload.encode()).hexdigest()[:32]
        with self.s.lock:
            cur = self.s.db.cursor()
            cur.execute("begin immediate")
            try:
                if not cur.execute("select 1 from assertion where version=?", (version,)).fetchone():
                    cur.execute("update assertion set superseded_by=? where fact_key=? and superseded_by is null",
                                (version, fact_key))
                    cur.execute("insert into assertion values (?,?,?,?,?,null)",
                                (version, fact_key, type_, json.dumps(attrs, sort_keys=True), time.time()))
                    seen = {}
                    for role, ent in participants:
                        seen[role] = seen.get(role, -1) + 1
                        cur.execute("insert into participant values (?,?,?,?)", (version, role, seen[role], ent))
                if not cur.execute("select 1 from evidence where version=? and blob=? and locator=?",
                                   (version, evidence["blob"], evidence["locator"])).fetchone():
                    cur.execute("insert into evidence values (?,?,?,?,?,?)", (
                        version, evidence["blob"], evidence["url"], evidence["locator"], evidence["retrieved_at"],
                        evidence["method"]))
                cur.execute("commit")
            except BaseException:
                cur.execute("rollback")
                raise
        return version

    def touching(self, entity, types):
        """Current assertion versions of the given types with entity as a participant."""
        return [v for (v,) in self.s.q(
            f"select distinct a.version from participant p join assertion a on a.version=p.version "
            f"where p.entity=? and a.superseded_by is null and a.type in ({','.join('?' * len(types))}) "
            f"order by a.version", entity, *types)]

    def assertion(self, version):
        (fk, t, attrs, rec, sup), = self.s.q(
            "select fact_key, type, attrs, recorded_at, superseded_by from assertion where version=?", version)
        parts = self.s.q("select role, ordinal, entity from participant where version=? order by role, ordinal", version)
        ev = self.s.q("select blob, url, locator, retrieved_at, method from evidence where version=?", version)
        return {"version": version, "fact_key": fk, "type": t, "attrs": json.loads(attrs), "recorded_at": rec,
                "superseded_by": sup, "participants": [{"role": r, "entity": e} for r, _, e in parts],
                "evidence": [dict(zip(("blob", "url", "locator", "retrieved_at", "method"), x)) for x in ev]}

    def degree(self, entity, types):
        return self.s.q(f"select count(*) from participant p join assertion a on a.version=p.version where p.entity=? "
                        f"and a.superseded_by is null and a.type in ({','.join('?' * len(types))})", entity, *types)[0][0]

    def trace(self, start, via, depth=2, limit=1000, expand=None, max_degree=10_000, blocked=None):
        """Whole assertions reachable from start through assertions of types `via`, at most depth hops.

        expand(entity, types) may load missing evidence before an entity is expanded. An entity other than start
        with more than max_degree current assertions is a hub: it is reported in `blocked` and not expanded
        (bench/README.md: an unblocked hub made the SQLite two-hop query take 15 s at a million assertions).
        Returns (assertions, truncated) where truncated is True when limit stopped the walk; a hop is never split.
        """
        seen_v, seen_e, frontier, out = set(), {start}, [start], []
        blocked = set() if blocked is None else blocked
        for _ in range(depth):
            nxt = []
            for e in frontier:
                if expand:
                    expand(e, via)
                if e != start and self.degree(e, via) > max_degree:
                    blocked.add(e)
                    continue
                for v in self.touching(e, via):
                    if v in seen_v:
                        continue
                    seen_v.add(v)
                    a = self.assertion(v)
                    out.append(a)
                    for p in a["participants"]:
                        if p["entity"] not in seen_e:
                            seen_e.add(p["entity"])
                            nxt.append(p["entity"])
            if len(out) >= limit:
                return out, True
            frontier = nxt
        return out, False


class Incidence:
    """Snapshot incidence arrays (CSR, both directions) for repeated traversal.

    edge_ptr[e]..edge_ptr[e+1] index member/role of hyperedge e; vert_ptr[v]..vert_ptr[v+1] index vert_edges.
    Memory with E edges, V vertices and M memberships: 8(E+1) + 8(V+1) + 4M + M + 4M bytes before dictionaries.
    """

    def __init__(self, edges, members, roles, n_vertices):
        """edges : int array, hyperedge id per membership; members : int vertex ids; roles : uint8 role codes."""
        order = np.lexsort((members, edges))
        e, m = edges[order], members[order]
        n_edges = int(e.max()) + 1 if e.size else 0
        self.edge_ptr = np.zeros(n_edges + 1, np.int64)
        np.cumsum(np.bincount(e, minlength=n_edges), out=self.edge_ptr[1:])
        self.member = m.astype(np.int32)
        self.role = roles[order].astype(np.uint8)
        vo = np.argsort(m, kind="stable")
        self.vert_ptr = np.zeros(n_vertices + 1, np.int64)
        np.cumsum(np.bincount(m, minlength=n_vertices), out=self.vert_ptr[1:])
        self.vert_edges = e[vo].astype(np.int32)

    @property
    def nbytes(self):
        return sum(a.nbytes for a in (self.edge_ptr, self.member, self.role, self.vert_ptr, self.vert_edges))

    def edges_of(self, v):
        return self.vert_edges[self.vert_ptr[v]:self.vert_ptr[v + 1]]

    def members_of(self, e):
        return self.member[self.edge_ptr[e]:self.edge_ptr[e + 1]]

    def two_hop_edges(self, v):
        """Hyperedges within two hops of v: those touching v, then those touching any of their members."""
        first = self.edges_of(v)
        if not first.size:
            return first
        verts = np.unique(np.concatenate([self.members_of(e) for e in first]))
        return np.unique(np.concatenate([self.edges_of(u) for u in verts]))
