"""Check published proof against a repository benchmark manifest."""

import argparse
import json
import subprocess
from functools import lru_cache
from pathlib import Path


def covers(anchor, citation):
    if anchor.startswith("action:"):
        _, run, attempt = anchor.split(":")
        workflow = citation.get("workflowRun", {})
        return (workflow.get("runId"), workflow.get("attempt")) == (int(run), int(attempt))
    path, fragment = anchor.split(":", 1)
    location = citation["evidence"].get("location", {})
    return (Path(location.get("path", "")).name == path
            and fragment in citation.get("quote", ""))


def workflow_quote(citation, captured):
    ref = citation["workflowRun"]
    run = next((r for r in captured["runs"]
                if (r["id"], r["run_attempt"]) == (ref["runId"], ref["attempt"])), None)
    if run is None or run["head_sha"] != ref["reportedHead"]:
        return False
    labels = {"Run ID": "id", "Workflow ID": "workflow_id", "Attempt": "run_attempt",
              "Event": "event", "Status": "status", "Conclusion": "conclusion",
              "Created": "created_at", "Updated": "updated_at", "Reported head commit": "head_sha",
              "Reported head branch": "head_branch", "Observed workflow name": "name"}
    expected = {f"{label}: {run[key]}" for label, key in labels.items() if key in run}
    expected.add(f"Reported head repository ID: {run['head_repository']['id']}")
    for workflow in captured["workflows"]:
        if workflow["id"] == run["workflow_id"]:
            expected.update((f"Observed workflow path: {workflow['path']}", f"Observed workflow name: {workflow['name']}"))
    return citation["quote"] in expected


@lru_cache(maxsize=64)
def git_blob(repo, revision, path):
    oid = subprocess.check_output(["git", "-C", str(repo), "rev-parse", f"{revision}:{path}"], text=True).strip()
    return oid, subprocess.check_output(["git", "-C", str(repo), "cat-file", "blob", oid])


def graph_anchor(anchor, citations, repo):
    if repo is None or anchor.startswith("action:"):
        return False
    expected_path, fragment = anchor.split(":", 1)
    for citation in citations:
        hit = citation.get("graph", {}).get("hit", {})
        target = hit.get("target")
        if hit.get("resolution") != "resolved" or not target or Path(target["path"]).name != expected_path:
            continue
        oid, blob = git_blob(repo, citation["evidence"]["revision"], target["path"])
        start, end = target["startByte"], target["endByte"]
        if (target["blob"] == oid and blob[start:end].decode() == hit["name"]
                and blob[:start].count(b"\n") + 1 == target["startLine"]
                and fragment.encode() in blob.splitlines()[target["startLine"] - 1]):
            return True
    return False


def audit(questions, results, states=None, captures=None, cache=None):
    indexed = {row["id"]: row for row in results}
    ids = [q["id"] for q in questions]
    if len(set(ids)) != len(ids) or len(indexed) != len(results) or set(ids) != set(indexed):
        raise ValueError("Missing, extra or duplicate case IDs")
    report = []
    for case in questions:
        row = indexed[case["id"]]
        request = row["request"]
        answer = row.get("answer") or {}
        citations = answer.get("citations", [])
        checks = row.get("citationReopenChecks", [])
        abstain = case["expected"].startswith("Abstain.")
        issues = []
        if row.get("problem") or row["scope"] != case["scope"] or request["query"] != case["query"]:
            issues.append("Request, scope or execution mismatch")
        if answer.get("outcome") != ("insufficientEvidence" if abstain else "answered"):
            issues.append("Unexpected outcome")
        if bool(citations) == abstain:
            issues.append("Unexpected citation count")
        if len(checks) != len(citations) or any(value is not True for value in checks):
            issues.append("Citation reopen failed or missing")
        if case.get("runId") and (request.get("actionsRunId"), request.get("actionsRunAttempt")) != (case["runId"], 1):
            issues.append("Selected run and attempt missing or incorrect in request")
        if states:
            state = states[case["scope"]]
            if (request.get("branch"), request.get("repositoryId")) != (state["branch"], state["repositoryId"]):
                issues.append("Wrong repository or branch")
            if case["id"].startswith("H") and request.get("historyCommit") != state["head"]:
                issues.append("Wrong comparison commit")
            for c in citations:
                evidence = c["evidence"]
                if run := c.get("workflowRun"):
                    if captures is not None and not workflow_quote(c, captures[case["scope"]]):
                        issues.append("Workflow quote does not match its recorded field")
                    if run["reportedHead"] != state["head"] or run["repositoryId"] != state["repositoryId"]:
                        issues.append("Workflow belongs to another checkout")
                elif comparison := c.get("comparison"):
                    if (comparison["child"], comparison["parent"]) != (state["head"], state["firstParent"]):
                        issues.append("Wrong diff edge")
                    side = {"after": "child", "before": "parent"}.get(comparison["side"])
                    if not side or evidence["revision"] != comparison[side]:
                        issues.append("Wrong diff side")
                elif evidence["revision"] != state["head"]:
                    issues.append("Wrong source revision")
        missing = [a for a in case["requiredAnchors"] if not any(covers(a, c) for c in citations)]
        graph_proofs = []
        if cache and states:
            repo_name = states[case["scope"]]["repository"].split("/")[-1]
            fixture_names = {"aho-corasick": "aho", "json": "serde"}
            repo = cache / "git" / (fixture_names.get(repo_name, repo_name) + ".git")
            graph_proofs = [anchor for anchor in missing if graph_anchor(anchor, citations, repo)]
            missing = [anchor for anchor in missing if anchor not in graph_proofs]
        report.append(dict(graphAnchors=graph_proofs, id=case["id"], issues=issues, anchorsForReview=missing,
                           citations=len(citations), reopened=sum(v is True for v in checks)))
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("questions", type=Path)
    parser.add_argument("results", type=Path)
    parser.add_argument("--cache", type=Path, help="Frozen cache containing the pinned graph target blobs")
    args = parser.parse_args()
    directory = args.results.parent / "preflight"
    states = {p.parent.name: json.loads(p.read_text()) for p in directory.glob("*/result.json")}
    captures = {p.parent.name: json.loads(p.read_text()) for p in directory.glob("*/pinned-input-attempts.json")}
    report = audit(json.loads(args.questions.read_text()),
                   [json.loads(line) for line in args.results.read_text().splitlines()], states, captures or None, args.cache)
    print(json.dumps(report, indent=2))
    raise SystemExit(any(case["issues"] for case in report))
