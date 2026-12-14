"""Rescore measured Qwen prompts offline, with no generator or model access."""

import csv
import json
import statistics
import sys
from pathlib import Path


def lines(ranges):
    result = set()
    for path, start, end in ranges:
        if not path or not 1 <= start <= end:
            raise ValueError(f"Invalid source interval: {path} {start}-{end}")
        result.update((path, line) for line in range(start, end + 1))
    return result


def admit(case, limit):
    # Measurements are for the entire rendered prompt at each prefix length.
    for offset, tokens in enumerate(case["tokens"]):
        size = len(case["picked"]) - offset
        if tokens <= limit:
            return lines(case["picked"][:size]), tokens
    raise ValueError(f"Missing measurement at {limit} for {case['id']}")


def compare(case):
    costs = case["tokens"]
    if len(case["picked"]) != 5 or not 1 <= len(costs) <= 4 or min(costs) <= 0:
        raise ValueError(f"Invalid ranked prefixes for {case['id']}")
    old, old_tokens = admit(case, 3455)
    new, new_tokens = admit(case, 6000)
    required = lines(case["gold"])
    if not required:
        raise ValueError(f"Missing evidence for {case['id']}")
    return dict(
        id=case["id"], suite=case["suite"], repo=case["repo"], revision=case["revision"],
        question=case["question"], expected=case["expected"], required=len(required),
        before=len(required & old), after=len(required & new),
        added=len(required & (new - old)), lost=len(required & (old - new)),
        tokens_before=old_tokens, tokens_after=new_tokens,
    )


def summary(rows):
    for name in ("before", "after"):
        complete = sum(row[name] == row["required"] for row in rows)
        recall = statistics.mean(row[name] / row["required"] for row in rows)
        tokens = statistics.mean(row["tokens_" + name] for row in rows)
        print(f"{name}  {complete}/{len(rows)}  recall {recall:.2%}  tokens {tokens:.1f}",
              file=sys.stderr)


def main():
    cases = Path(__file__).with_name("cases.jsonl").read_text(encoding="utf-8").splitlines()
    rows = [compare(json.loads(line)) for line in cases]
    if len(rows) != 254 or len({r["id"] for r in rows}) != len(rows):
        raise ValueError("Expected 254 distinct questions")
    summary(rows)
    for suite in sorted({row["suite"] for row in rows}):
        print(suite, file=sys.stderr)
        summary([row for row in rows if row["suite"] == suite])
    writer = csv.DictWriter(sys.stdout, fieldnames=list(rows[0]))
    writer.writeheader()
    writer.writerows(rows)


if __name__ == "__main__":
    main()
