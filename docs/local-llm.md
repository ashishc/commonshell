# Local model benchmark and routing defaults

Model: `qwen3:30b-a3b` (Ollama 0.40, Q4, 18 GB) on an Apple M1 Pro, 32 GB.
Throughput: ~42 tokens/s; first call after load ~30 s.
Outputs were graded by Claude (2026-11-07).

| Purpose | Time | Grade | Notes | Default route |
|---|---|---|---|---|
| `.side` test generation | 4 s | A | Correct commands and locators | local first |
| Summarize | 28 s | B | Good answer; leaked `<think>` text despite `think: false` (now stripped) | local first |
| Plan (simple goal) | ~10 s warm | B- | Valid, but every task chained to the previous one | local first |
| Plan (complex goal) | 13 s | C | Shallow; invented latency numbers as criteria | local first, learned |
| Classify difficulty | 4 s | C | Called a simple rename "hard" | Claude first |
| Reflect (patterns) | 4 s | D | Near-duplicate patterns, wrong scope, lost the key selector | Claude first |
| Rust code, one shot | 275 s | D | Did not compile | compile/test loop only |
| Visual check | - | - | Model has no vision | Claude only |

How the defaults adapt: every call is logged in `llm_calls`. Output that is
not valid JSON, does not match the schema, or fails validation escalates to
Claude and counts as a local failure. If local success over the last 20 calls
for a purpose drops below 60%, Claude goes first (local is re-probed every 10th
call). Step 3 will also count user replans/edits of a local plan as failures.

Practical notes:
- Set `num_ctx` explicitly; Ollama's default context silently truncates long prompts.
- Schema-constrained output (`format`) was valid JSON in 5/5 runs.

Rerun: `python3 tools/bench.py qwen3:30b-a3b results.json`, then grade the outputs.
