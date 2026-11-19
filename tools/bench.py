"""Benchmark a local Ollama model on the task types Commonshell will route.

Writes one JSON result per task to results.json for manual grading.
Stdlib only.
"""
import json
import sys
import time
import urllib.request

MODEL = sys.argv[1] if len(sys.argv) > 1 else "qwen3:30b-a3b"
OUT = sys.argv[2] if len(sys.argv) > 2 else "results.json"

PLAN_SCHEMA = {
    "type": "object",
    "properties": {
        "tasks": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "key": {"type": "string"},
                    "title": {"type": "string"},
                    "acceptance_criteria": {"type": "array", "items": {"type": "string"}},
                    "depends_on": {"type": "array", "items": {"type": "string"}},
                    "estimate_minutes": {"type": "integer"},
                },
                "required": ["key", "title", "acceptance_criteria", "depends_on", "estimate_minutes"],
            },
        }
    },
    "required": ["tasks"],
}

PATTERN_SCHEMA = {
    "type": "object",
    "properties": {
        "patterns": {
            "type": "array",
            "maxItems": 2,
            "items": {
                "type": "object",
                "properties": {
                    "trigger": {"type": "string"},
                    "guidance": {"type": "string"},
                    "scope": {"type": "string", "enum": ["global", "repo", "language", "site"]},
                    "confidence": {"type": "number"},
                },
                "required": ["trigger", "guidance", "scope", "confidence"],
            },
        }
    },
    "required": ["patterns"],
}

SIDE_SCHEMA = {
    "type": "object",
    "properties": {
        "name": {"type": "string"},
        "commands": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "command": {"type": "string"},
                    "target": {"type": "string"},
                    "value": {"type": "string"},
                },
                "required": ["command", "target", "value"],
            },
        },
    },
    "required": ["name", "commands"],
}

ROUTE_SCHEMA = {
    "type": "object",
    "properties": {
        "difficulty": {"type": "string", "enum": ["trivial", "moderate", "hard"]},
        "reason": {"type": "string"},
    },
    "required": ["difficulty", "reason"],
}

TASKS = [
    {
        "id": "plan_simple",
        "kind": "planner",
        "schema": PLAN_SCHEMA,
        "prompt": "Break this goal into 3-6 concrete tasks with dependencies (use the task keys) "
        "and testable acceptance criteria.\nGoal: Add a dark mode toggle to a React settings page "
        "that persists in localStorage.",
    },
    {
        "id": "plan_hard",
        "kind": "planner",
        "schema": PLAN_SCHEMA,
        "prompt": "Break this goal into 5-10 concrete tasks with dependencies (use the task keys) "
        "and testable acceptance criteria.\nGoal: Add peer-to-peer sync between a Rust desktop app and "
        "a mobile app using Automerge CRDT documents over iroh QUIC, with QR-code pairing, "
        "device revocation, and a SQLite index rebuilt from the CRDT.",
    },
    {
        "id": "reflect",
        "kind": "reflector",
        "schema": PATTERN_SCHEMA,
        "prompt": "Extract 0-2 reusable patterns from this episode. Only extract a pattern if it would "
        "change future behaviour.\nEpisode: Task 'verify checkout flow on shop.example.com'. "
        "Attempt 1 failed: assertText on #total ran before prices loaded (element showed '$0.00'). "
        "User edited the test to add waitForElementPresent css=#app[data-ready]. Attempt 2 passed. "
        "Duration 4m vs 1m median for similar tasks.",
    },
    {
        "id": "side_gen",
        "kind": "side_writer",
        "schema": SIDE_SCHEMA,
        "prompt": "Write a Selenium IDE .side test (commands only) that: opens https://example.com/login, "
        "types 'demo' into #username and 'secret' into #password, clicks the submit button, waits for "
        ".dashboard to be visible, and asserts the h1 text is 'Welcome, demo'. Use standard Selenium IDE "
        "command names (open, type, click, waitForElementVisible, assertText) and locator prefixes "
        "(css=, id=, xpath=).",
    },
    {
        "id": "route_classify",
        "kind": "router",
        "schema": ROUTE_SCHEMA,
        "prompt": "Classify how hard this software task is for a small local LLM to do correctly. "
        "Task: 'Rename the field estimate_minutes to estimate_mins across a Rust struct, its serde "
        "attributes and two SQL queries.'",
    },
    {
        "id": "summarize",
        "kind": "summarizer",
        "schema": None,
        "prompt": "Summarize this test log in 2 sentences for a task history entry:\n"
        "[12:01:03] open https://shop.example.com ok\n[12:01:04] click css=.add-to-cart ok\n"
        "[12:01:04] assertText css=#total '$19.99' FAILED: got '$0.00'\n"
        "[12:01:04] console error: TypeError: cannot read properties of undefined (reading 'price')\n"
        "[12:01:05] network: GET /api/prices 503",
    },
    {
        "id": "rust_code",
        "kind": "codegen",
        "schema": None,
        "prompt": "Write a Rust function `fn topo_sort(nodes: &[String], edges: &[(String, String)]) "
        "-> Result<Vec<String>, String>` using Kahn's algorithm, where an edge (a, b) means a must come "
        "before b. Return Err naming a node in the cycle if there is one. Output only the code.",
    },
]


def run(task):
    body = {
        "model": MODEL,
        "messages": [{"role": "user", "content": task["prompt"]}],
        "stream": False,
        "think": False,
        "options": {"temperature": 0},
    }
    if task["schema"]:
        body["format"] = task["schema"]
    req = urllib.request.Request(
        "http://127.0.0.1:11434/api/chat",
        data=json.dumps(body).encode(),
        headers={"Content-Type": "application/json"},
    )
    t0 = time.time()
    with urllib.request.urlopen(req, timeout=600) as r:
        resp = json.load(r)
    elapsed = time.time() - t0
    text = resp["message"]["content"]
    valid = None
    if task["schema"]:
        try:
            json.loads(text)
            valid = True
        except json.JSONDecodeError:
            valid = False
    toks = resp.get("eval_count", 0)
    return {
        "id": task["id"],
        "kind": task["kind"],
        "seconds": round(elapsed, 1),
        "tokens_per_sec": round(toks / (resp.get("eval_duration", 1) / 1e9), 1) if toks else None,
        "json_valid": valid,
        "output": text,
    }


results = []
for t in TASKS:
    r = run(t)
    print(f"{r['id']:<16} {r['seconds']:>6}s  {r['tokens_per_sec']} tok/s  json_valid={r['json_valid']}", flush=True)
    results.append(r)

with open(OUT, "w") as f:
    json.dump(results, f, indent=2)
