"""Score retrieval only, without reading any generated answers or using a judge."""

import argparse
import json
import math
from pathlib import Path
from statistics import mean


def lines(ranges):
    return {line for start, end in ranges for line in range(start, end + 1)}


def identity(hit):
    loc = hit["location"]
    return (hit["source"], hit["trackedRef"], hit["revision"], loc["path"], loc["blob"],
            loc["startByte"], loc["endByte"], loc["startLine"], loc["endLine"])


def evaluate(case, scope, candidates, selected, cutoff=5):
    """Coverage includes contiguous additions. Ranking credit uses the frozen pool only."""
    gold = lines(case["lines"])
    if not gold:
        raise ValueError("Line recall requires an annotated question")

    def covered(hit):
        loc = hit["location"]
        if (hit["revision"] != scope["head"] or hit["trackedRef"] != "refs/heads/" + scope["branch"]
                or hit["source"] != f'github:{scope["id"]}:{loc["path"]}'):
            raise ValueError("Wrong repository or revision")
        if loc["path"] != scope["path"]:
            return set()
        return gold.intersection(range(loc["startLine"], loc["endLine"] + 1))

    pool = {identity(hit): covered(hit) for hit in candidates}
    if len(pool) != len(candidates) or len(set(map(identity, selected))) != len(selected):
        raise ValueError("Repeated passage")
    gains = [bool(pool.get(identity(hit))) for hit in selected]
    if len(selected) > cutoff:
        raise ValueError("Passage limit exceeded")
    ideal = min(sum(map(bool, pool.values())), cutoff)
    discount = [1 / math.log2(rank + 1) for rank in range(1, cutoff + 1)]
    found = set().union(*(covered(hit) for hit in selected))
    return {
        "lines": len(found), "total": len(gold), "missing": sorted(gold - found),
        "recall": len(found) / len(gold), "complete": found == gold,
        "rr": next((1 / i for i, gain in enumerate(gains, 1) if gain), 0),
        "ndcg": (sum(d for d, g in zip(discount, gains) if g) / sum(discount[:ideal])
                 if ideal else 0),
        "extra": sum(identity(h) not in pool for h in selected),
    }


def by_id(rows):
    indexed = {r["id"]: r for r in rows}
    if len(indexed) != len(rows):
        raise ValueError("Duplicate question")
    return indexed


def score(manifest, inputs, variants):
    questions = by_id([c for c in manifest["cases"] if c["lines"]])
    candidates = by_id(inputs)
    arms = {name: by_id(data) for name, data in variants.items()}
    if any(rows.keys() != questions.keys() for rows in [candidates, *arms.values()]):
        raise ValueError("Question set changed")
    expanded = any(len(row["hits"]) > 20 for row in candidates.values())
    results = {}
    for key, case in questions.items():
        scope = manifest["scopes"][case["scope"]]
        row = candidates[key]
        if (row["query"], row["branch"], row["repository"]) != (
                case["query"], scope["branch"], scope["id"]):
            raise ValueError("Search request changed")
        pool = row["hits"]
        scores = {"raw20": evaluate(case, scope, pool, pool[:20], 20)}
        if expanded:
            scores["raw50"] = evaluate(case, scope, pool, pool, 50)
        for name, data in arms.items():
            hits = [p["hit"] for p in data[key]["passages"]]
            if len(hits) > 5:
                raise ValueError("Passage limit exceeded")
            for k in (2, 5):
                scores[f"{name}{k}"] = evaluate(case, scope, pool, hits[:k], k)
        results[key] = scores
    totals = {}
    for name in next(iter(results.values())):
        arm = [r[name] for r in results.values()]
        totals[name] = {"complete": sum(r["complete"] for r in arm),
                        **{k: mean(r[k] for r in arm) for k in ("recall", "rr", "ndcg")}}
    return {"questions": results, "totals": totals}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("variants", nargs="+")
    args = parser.parse_args()

    def read(name):
        return json.loads((args.directory / (name + ".json")).read_text())

    print(json.dumps(score(read("frozen"), read("inputs"),
                           {arm: read(arm) for arm in args.variants}), indent=2))
