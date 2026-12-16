"""Minimal evidence bundles and origin-outage resilience (DESIGN.md, research features 3 and 4).

Legend:
    support : {fact: [alternative, ...]}, alternative = frozenset of artifacts needed together (a conjunction)
    bundle  : set of artifacts; it supports a fact when it contains one of the fact's alternatives
A plain hitting set is wrong when an alternative needs two files, so alternatives are kept as conjunctions.
"""
from itertools import product


def supports(bundle, support):
    return all(any(alt <= bundle for alt in alts) for alts in support.values())


def minimal_bundles(support, cost=None, cap=10_000):
    """Inclusion-minimal bundles supporting every fact, cheapest first; (bundles, complete).

    Enumerates one alternative per fact (a product over facts), so it is exact for small cases; cap bounds the
    number of combinations examined and complete is False when the cap stopped it. Minimal is not cheapest
    and not independent: ranking by cost is a separate step.
    """
    cost = cost or (lambda b: len(b))
    if any(not alts for alts in support.values()):
        return [], True  # some fact has no eligible evidence
    seen, n = set(), 0
    for choice in product(*support.values()):
        n += 1
        if n > cap:
            break
        seen.add(frozenset().union(*choice))
    minimal = [b for b in seen if not any(o < b for o in seen)]
    return sorted(minimal, key=lambda b: (cost(b), sorted(b))), n <= cap


def outages(support, origin):
    """{origin: facts that lose every alternative when that origin is unavailable}.

    origin : {artifact: originating publisher}. A mirror shares its origin, so it adds availability, not
    independent corroboration.
    """
    out = {}
    for o in sorted(set(origin.values())):
        lost = [f for f, alts in support.items() if not any(all(origin[a] != o for a in alt) for alt in alts)]
        out[o] = sorted(lost)
    return out
