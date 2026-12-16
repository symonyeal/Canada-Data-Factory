"""Comparative analytics and the accounting scenario for an origin-destination flow matrix.

Legend (one period):
    m[i][j] : people moving from region i to region j, m[i][i] is None (no reported flow)
    arr(a) = sum_i m[i][a],  dep(a) = sum_j m[a][j],  net(a) = arr(a) - dep(a)
    rate(a) = 1000 * net(a) / pop(a), pop being the July 1 population at the start of the period

The dashboard (atlas.js) implements the same formulas; gate.py checks its numbers against these.
"""
from statistics import median


def arr(m, a):
    return sum(r[a] for r in m if r[a] is not None)


def dep(m, a):
    return sum(x for x in m[a] if x is not None)


def net(m, a):
    return arr(m, a) - dep(m, a)


def rate(m, pop, a):
    """Net migration per 1,000 population."""
    return 1000 * net(m, a) / pop[a]


def change(now, base):
    """(absolute change, percentage change); percentage is None on a zero baseline."""
    return now - base, (100 * (now - base) / base if base else None)


def ranks(values):
    """Rank 1 = largest; ties share the better rank."""
    return [1 + sum(v > x for v in values) for x in values]


def compare(m, pop, a, b):
    """Rows of the comparison panel for focus a and peer b in one period."""
    rates = [rate(m, pop, i) for i in range(len(m))]
    rk = ranks(rates)
    return {"arrivals": (arr(m, a), arr(m, b)), "departures": (dep(m, a), dep(m, b)), "net": (net(m, a), net(m, b)),
            "rate": (rates[a], rates[b]), "rank": (rk[a], rk[b]), "median_rate": median(rates)}


def contributions(m_now, m_base, a):
    """Change in a's net balance from base to now, by counterparty j; the values sum to the change in net(a)."""
    return {j: (m_now[j][a] - m_now[a][j]) - (m_base[j][a] - m_base[a][j]) for j in range(len(m_now)) if j != a}


def scenario(m, routes, f):
    """Reduce each selected directed route (o, d) by fraction f; no rerouting or behavioural response.

    Returns the hypothetical matrix. Every route is counted once and both ends are recomputed, so national net
    migration stays zero up to float rounding (about 1e-11) while gross flows fall by f times the selected total.
    """
    if not 0 <= f <= 1:
        raise ValueError("fraction must be in [0, 1]")
    sel = set(routes)
    return [[None if x is None else x * (1 - f) if (i, j) in sel else x for j, x in enumerate(r)] for i, r in enumerate(m)]


def route_set(kind, a, b, n):
    """Named route selections offered by the scenario lab."""
    return {"focus_to_peer": [(a, b)], "peer_to_focus": [(b, a)],
            "focus_departures": [(a, j) for j in range(n) if j != a],
            "focus_arrivals": [(i, a) for i in range(n) if i != a]}[kind]
