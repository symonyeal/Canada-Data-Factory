import random
from itertools import combinations

from canada_data.research import minimal_bundles, outages, supports

F = frozenset


def brute(support):
    arts = sorted({a for alts in support.values() for alt in alts for a in alt})
    ok = [F(c) for k in range(len(arts) + 1) for c in combinations(arts, k) if supports(F(c), support)]
    return {b for b in ok if not any(o < b for o in ok)}


def test_matches_exhaustive_enumeration_on_random_small_cases():
    rng = random.Random(3)
    for _ in range(300):
        arts = [f"a{i}" for i in range(rng.randint(1, 7))]
        support = {f"f{j}": [F(rng.sample(arts, rng.randint(1, min(2, len(arts))))) for _ in range(rng.randint(1, 3))]
                   for j in range(rng.randint(1, 4))}
        got, complete = minimal_bundles(support)
        assert complete and set(got) == brute(support), support


def test_conjunction_is_not_a_hitting_set():
    # fact x needs both files of a pair; a hitting set would wrongly accept {p}
    support = {"x": [F({"p", "q"})], "y": [F({"p"}), F({"r"})]}
    got, _ = minimal_bundles(support)
    assert got == [F({"p", "q"})] and not supports(F({"p"}), support)


def test_cost_ranking_cap_and_unsupported_fact():
    support = {"x": [F({"big"}), F({"s1", "s2"})]}
    size = {"big": 100, "s1": 1, "s2": 1}
    got, _ = minimal_bundles(support, cost=lambda b: sum(size[a] for a in b))
    assert got == [F({"s1", "s2"}), F({"big"})]
    many = {f"f{i}": [F({f"a{i}"}), F({f"b{i}"})] for i in range(12)}  # 4096 combinations
    _, complete = minimal_bundles(many, cap=100)
    assert not complete
    assert minimal_bundles({"x": []}) == ([], True)


def test_outage_by_origin_counts_mirrors_as_the_same_origin():
    support = {"rate": [F({"valet.json"}), F({"mirror.csv"})], "recall": [F({"notice.html", "dpd.json"})]}
    origin = {"valet.json": "Bank of Canada", "mirror.csv": "Bank of Canada", "notice.html": "Health Canada",
              "dpd.json": "Health Canada"}
    assert outages(support, origin) == {"Bank of Canada": ["rate"], "Health Canada": ["recall"]}
    origin["mirror.csv"] = "Statistics Canada"  # an independent republication
    assert outages(support, origin)["Bank of Canada"] == []
