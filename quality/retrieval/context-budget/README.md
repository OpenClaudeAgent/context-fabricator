# Prompt budget regression set

Run `python3 quality/retrieval/context-budget/score.py > questions.csv` from the repository root. This offline rescore requires only Python. The output contains the questions, expected answers, evidence counts and input costs. All 254 cases have been used in development.

Each record in [cases.jsonl](cases.jsonl) pins the repository and commit. The five ordered source intervals in `picked` are frozen after hybrid retrieval and Rust selection. Intervals are inclusive and one-based. The `gold` intervals and expected answer are evaluation data only. No repository contents or weights are bundled.

The December 14 replay used the Answers renderer at `7957303` with an English response preference, the ordinary code path and Qwen3-4B-Instruct-2507 Q4_K_M. The tokenizer measured each full chat input, including instructions and line numbers, with generation disabled. The `tokens` array starts with all five passages, then four, then three and so on until the first prefix that fit 3,455 tokens. Every case fit before compact alternatives were needed. The scorer selects the first measured prefix that fits each input cap. A new model, ranking, template or smaller cap requires fresh measurements.

| Input limit | All annotated lines | Mean line recall | Mean input tokens |
| --- | ---: | ---: | ---: |
| 3,455 | 140/254 | 67.37% | 2,915.5 |
| 6,000 | 187/254 | 81.60% | 4,450.7 |

A longer prefix preserves all earlier passages by construction. Of the 47 additional complete cases, 42 came from the original set, three from the two-file set and two from the test questions. Eight mixed questions still lacked complete evidence. The metric scores evidence availability. Answer correctness, citation accuracy and generation latency require separate tests.
