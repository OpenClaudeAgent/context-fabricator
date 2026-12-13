"""Replay the reviewed suite against the locally installed frozen benchmark kit."""

import argparse
import importlib.util
from contextlib import ExitStack
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import uuid

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
FROZEN = "8a7233f23988386a756b6c7f26b569761c179e5c5f126dd08a2f29c346984aa9"


def run_case(kit, case, context, output, original):
    state = context["state"]
    body = dict(query=case["query"], repositoryId=state["repositoryId"], branch=state["branch"],
                requestId=str(uuid.uuid4()), inspectPipeline=True)
    if case["id"].startswith("H"):
        body["historyCommit"] = state["head"]
    if "runId" in case and (not original or case["id"].startswith("A")):
        body.update(actionsRunId=case["runId"], actionsRunAttempt=1)
    started = time.monotonic()
    answer, trace, problem = kit.worker.request_answer(context["api"], body)
    checks = [kit.reopen(citation, context) for citation in (answer or {}).get("citations", [])]
    row = dict(id=case["id"], scope=case["scope"], request=body, answer=answer, problem=problem,
               traceId=trace, elapsedMs=round(1000 * (time.monotonic() - started)), citationReopenChecks=checks)
    kit.worker.append(output / "results.ndjson", row)
    if trace:
        kit.record_trace(context["api"], trace, "api_answer", output / "traces", case["id"] + ".json")
    if context["traffic"]:
        raise RuntimeError(f"Unexpected provider traffic in {case['id']}")
    print(case["id"], (answer or {}).get("outcome", "error"), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kit", type=Path, default=ROOT / ".artifacts/evidence/bench40-preview10")
    parser.add_argument("--binary", type=Path, default=ROOT / "backend/target/debug/ctxfab-server")
    parser.add_argument("--models", type=Path, default=Path.home() / "Library/Application Support/ContextFabricator/inference")
    parser.add_argument("--cases", nargs="+", help="Run only these case IDs")
    parser.add_argument("--original", action="store_true", help="Replay the original questions and request scopes for a paired historical comparison")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    sys.path.insert(0, str(args.kit.resolve()))
    module = importlib.util.spec_from_file_location("frozen_repository_kit", args.kit / "run.py")
    kit = importlib.util.module_from_spec(module)
    module.loader.exec_module(kit)

    read, digest = kit.read, kit.worker.digest
    cache = Path(read(args.kit / "cache-receipt.json")["directory"])
    manifest = read(cache / "manifest.json")
    questions = (args.kit if args.original else HERE) / "questions.json"
    if digest(args.kit / "questions.json") != FROZEN or manifest["datasetSha256"] != FROZEN:
        raise ValueError("Original fixture manifest mismatch")
    original, cases = read(args.kit / "questions.json"), read(questions)
    def fixtures(rows):
        return [{k: v for k, v in row.items() if k != "query"} for row in rows]
    if fixtures(original) != fixtures(cases):
        raise ValueError("Scopes, case IDs or ground truth changed")
    if args.cases:
        if not set(args.cases) <= {case["id"] for case in cases}:
            parser.error("Unknown case ID")
        cases = [case for case in cases if case["id"] in args.cases]
    weights = args.models / "Qwen3-4B-Instruct-2507-Q4_K_M.gguf"
    embed = args.models / "Qwen3-Embedding-0.6B-Q8_0.gguf"
    vectors = cache / "hybrid-vectors.sqlite3"
    vmeta = read(cache / "hybrid-vectors.json")
    expected = kit.embedding_cache.metadata(cache, manifest)
    hashes = [(weights, manifest["modelSha256"]), (embed, expected["weightSha256"]), (vectors, vmeta["sha256"])]
    hashes.extend((cache / "databases" / (name + ".sqlite3"), h) for name, h in manifest["databases"].items())
    if any(vmeta[k] != v for k, v in expected.items()) or any(digest(p) != h for p, h in hashes):
        raise ValueError("Frozen worker, database or vector identity mismatch")
    kit.REPORT = output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    (output / "traces").mkdir()
    shutil.copy2(questions, output / "questions.json")
    states = {s["scope"]: s for s in read(cache / "preflight.json")}
    with tempfile.TemporaryDirectory(prefix="ctxfab-bench-") as tmp, ExitStack() as stack:
        work = Path(tmp)
        (work / "replay").mkdir()
        subprocess.run(["ditto", "-x", "-k", next(cache.glob("*.zip")), work], check=True)
        kit.worker.ENGINE = runtime = next(work.rglob("llama-server"))
        if digest(runtime) != manifest["runtimeSha256"]:
            raise ValueError("Runtime identity mismatch")
        binary = work / "ctxfab-benchmark-server"
        shutil.copy2(args.binary, binary)
        kit.save(output / "identity.json", dict(backendSha256=digest(binary), modelSha256=digest(weights),
                 datasetSha256=digest(questions), fixtureDatasetSha256=FROZEN, runtimeSha256=digest(runtime), cases=[c["id"] for c in cases],
                 vectorCacheSha256=digest(vectors), embeddingWeightsSha256=digest(embed)))
        kit.worker.WEIGHT = weights
        _, port, key = stack.enter_context(kit.worker.real_worker(work, output))
        _, ep, ek = stack.enter_context(kit.embedding_cache.worker(runtime, embed, work, output))
        for scope in dict.fromkeys(case["scope"] for case in cases):
            context = kit.restore(work, binary, scope, cache, states[scope], port, key,
                                  (vectors, vmeta["scopes"]), (kit.embedding_cache.SETTINGS, ep, ek, embed))
            with context["exit"]:
                for case in cases:
                    if case["scope"] == scope:
                        run_case(kit, case, context, output, args.original)


if __name__ == "__main__":
    main()
