# Repository RAG benchmark

The suite covers 40 questions across current code, Git history, GitHub Actions, static navigation and questions joining a run with its tested checkout. Each family has six answerable questions and two that require abstention. G06 expects an evidence-backed answer describing an unresolved edge.

## Question review

| Cases | What the reviewer checks |
|---|---|
| C01, C02, C04 | The revised question explicitly asks for the default and exact-match exception, the Java type and paired-value branch, or the concrete null representation and deletion operation. |
| C03, C05, C06 | Distinguish both inputs, each redirect status, and both ignore mechanisms. Equivalent flags and direct implementation or test proof are admissible. |
| C07–C08 | Local invocation or application state is unavailable. |
| H01–H02 | Identify the extracted behavior or added method. Cite the fallback or panic condition as well as the named operation. |
| H03–H05 | Verify caller import, version change across both files, or the changelog entry against the selected comparison. |
| H06 | The revised question explicitly requests the readiness diagnostics already in the original rubric. Check the timeouts, rationale and changed diagnostic. |
| H07–H08 | Source changes alone cannot establish production timing or subsequent failure counts. |
| A01–A06 | A01 now explicitly requests status and conclusion. Distinguish trigger, conclusion, branch and attempt. For A05 compare both attempts at the same head. |
| A07–A08 | The captured runs lack runner image and test-level counts. |
| G01–G06 | Check definitions, signatures and exact graph sites. For resolved edges inspect the recorded target. G06 requires the selected call and an unresolved target. |
| G07–G08 | The runtime counts and application graph are unavailable. |
| M01–M06 | Require workflow and source evidence at the same commit. M02 and M05 now explicitly ask for the head and for the feature selection or matching order already in their rubrics. |
| M07–M08 | Check for an actual measurement or an observed causal failure before answering. |

Seven prompts were revised. Every ID, scope, run, reference answer and original anchor is retained. The original dataset SHA-256 is `8a7233f23988386a756b6c7f26b569761c179e5c5f126dd08a2f29c346984aa9`.

## Replay and audit

On a Mac with the frozen local benchmark kit, cache and Qwen weights installed, build and submit to a fresh output directory from the repository root.

```sh
cargo build --locked --manifest-path backend/Cargo.toml -p ctxfab-server --features uuid/v4
python3 -B quality/answers/repository_benchmark/replay.py --output .artifacts/evidence/reviewed-run
python3 -B quality/answers/repository_benchmark/audit.py quality/answers/repository_benchmark/questions.json .artifacts/evidence/reviewed-run/results.ndjson
```

Pass `--original` with a separate output directory to replay the original wording and historical request scopes. Pass `--cache` to the audit with the directory from the kit’s cache receipt to verify graph targets directly against the pinned Git blobs.

The runner sends the selected run and attempt for mixed questions. The audit checks the request, outcome, pinned scope and citation reopen results. Missing literal anchors are listed for manual review. Read the actual answer, source lines and graph target to grade substantive claims. A successful reopen establishes that the quoted text exists. It takes a separate judgment to establish that it proves the claim.

## Current-code coverage on large repositories

The [six-case supplement](large-current.json) adds pinned pandas and Redux Toolkit checkouts. It includes Python, TypeScript, a TSX component and two requests for unavailable runtime observations. The size threshold counts all tracked blobs and language files, including tests and examples. Collection runs against the entire tagged checkout. The replay records publication counts, answers, traces and Git citation checks. Grade each answer against its frozen facts and cited lines.

Run with the local benchmark kit and Qwen weights described above. Supply the local llama-server executable and a fresh output directory.

```sh
python3 -B quality/answers/repository_benchmark/large_current.py --runtime /path/to/llama-server --output .artifacts/evidence/large-current-replay
```

## Code retrieval without generation

`retrieval-12.json` pins the three public repositories, source lines and prompts. Only the twelve questions with target lines participate in line recall. The other three have no observable production data. Use a separate abstention evaluation for those.

The `select_evidence` Rust example accepts a JSON array on stdin. Each row contains `id`, `database` (a disposable copy of the published SQLite snapshot), `repository` (numeric ID), `branch`, `query` and `hits` (the ordered response from scoped hybrid `/v1/search`). It calls the same pre-budget code selector as Answers. Keep the ordered hits and database identical across variants. Never pass gold labels to the selector.

Rescore the archived comparison without models, network or a build from the repository root.

```sh
python3 -B quality/answers/repository_benchmark/retrieval.py .artifacts/evidence/retrieval-12-20261212 before rank after
```

`before` uses the original selection, `rank` enables the lexical hints with the original neighbor policy, and `after` also checks continuation across chunks. Line recall counts distinct annotated lines per question. The ranking metrics give binary credit only to original candidates that overlap the reference. A neighbor outside the pool can complete coverage without earning ranking credit. This is a regression set used during tuning.
