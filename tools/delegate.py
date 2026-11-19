#!/usr/bin/env python3
"""Hand a coding task to the local model and iterate until a check passes.

    python3 tools/delegate.py --spec spec.md \
        --write crates/cs-core/src/foo.rs \
        --context crates/cs-core/src/lib.rs crates/cs-core/src/store.rs \
        --check "cargo test -q -p cs-core"

The model may only write the --write paths. After each round the check
command runs; on failure its output goes back to the model. Every round is
logged under .delegate/<timestamp>/ for review. Exit code 0 = check passed.
Stdlib only.
"""
import argparse
import json
import os
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

SYSTEM = """You are a senior software engineer implementing a task from a written spec.
- Follow the spec exactly: names, signatures, behaviour, test ids and the listed tests.
- Match the style of the context files: naming, error handling, comment density.
- Return the COMPLETE contents of every file you write, not a diff or excerpt.
- Only write the files you are allowed to write.
- Do not add dependencies unless the spec allows it."""

OUTPUT_SCHEMA = {
    "type": "object",
    "properties": {
        "files": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {"path": {"type": "string"}, "content": {"type": "string"}},
                "required": ["path", "content"],
            },
        },
        "notes": {"type": "string"},
    },
    "required": ["files", "notes"],
}


def chat(host, model, messages, think, num_ctx, num_predict):
    body = {
        "model": model,
        "messages": messages,
        "stream": False,
        "think": think,
        "format": OUTPUT_SCHEMA,
        # The cap stops a model stuck repeating itself; the round then counts as
        # invalid JSON and is retried.
        "options": {"temperature": 0.2, "num_ctx": num_ctx, "num_predict": num_predict, "repeat_penalty": 1.05},
    }
    req = urllib.request.Request(
        f"{host}/api/chat", data=json.dumps(body).encode(), headers={"Content-Type": "application/json"}
    )
    with urllib.request.urlopen(req, timeout=3600) as r:
        return json.load(r)


def tail(text, lines=150):
    parts = text.splitlines()
    return "\n".join(parts[-lines:])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--spec", required=True, help="Markdown spec file")
    ap.add_argument("--write", nargs="+", required=True, help="Files the model may create or replace")
    ap.add_argument("--context", nargs="*", default=[], help="Read-only files shown to the model")
    ap.add_argument("--check", required=True, help="Shell command that must exit 0")
    ap.add_argument("--max-rounds", type=int, default=5)
    ap.add_argument("--model", default=os.environ.get("LOCAL_LLM_MODEL", "qwen3:30b-a3b"))
    ap.add_argument("--host", default=os.environ.get("OLLAMA_HOST", "http://127.0.0.1:11434"))
    ap.add_argument("--no-think", action="store_true", help="Disable the model's reasoning mode")
    ap.add_argument("--num-ctx", type=int, default=32768)
    ap.add_argument("--num-predict", type=int, default=12000, help="Max tokens per answer")
    args = ap.parse_args()

    allowed = {os.path.normpath(p) for p in args.write}
    log_dir = Path(".delegate") / time.strftime("%Y%m%d-%H%M%S")
    log_dir.mkdir(parents=True, exist_ok=True)

    ctx = []
    for p in args.context + [w for w in args.write if Path(w).exists()]:
        ctx.append(f"### {p}\n```\n{Path(p).read_text()}\n```")
    prompt = (
        f"## Spec\n{Path(args.spec).read_text()}\n\n"
        f"## Files you may write\n" + "\n".join(f"- {p}" for p in args.write) + "\n\n"
        f"## Context files (current contents)\n" + "\n\n".join(ctx) + "\n\n"
        f"After you answer, this check runs and must pass: `{args.check}`"
    )
    messages = [{"role": "system", "content": SYSTEM}, {"role": "user", "content": prompt}]

    for rnd in range(1, args.max_rounds + 1):
        t0 = time.time()
        resp = chat(args.host, args.model, messages, not args.no_think, args.num_ctx, args.num_predict)
        content = resp["message"]["content"]
        (log_dir / f"round{rnd}-response.json").write_text(content)
        try:
            out = json.loads(content)
        except json.JSONDecodeError as e:
            print(f"round {rnd}: invalid JSON from model ({e}); retrying", flush=True)
            # Don't feed a runaway answer back; ask again from the same point.
            if resp.get("done_reason") != "length":
                messages += [{"role": "assistant", "content": content},
                             {"role": "user", "content": "That was not valid JSON. Answer again with the full JSON object."}]
            continue

        written = []
        for f in out["files"]:
            path = os.path.normpath(f["path"])
            if path not in allowed:
                print(f"round {rnd}: ignored write to disallowed path {path}", flush=True)
                continue
            Path(path).parent.mkdir(parents=True, exist_ok=True)
            Path(path).write_text(f["content"])
            written.append(path)

        check = subprocess.run(args.check, shell=True, capture_output=True, text=True)
        output = check.stdout + check.stderr
        (log_dir / f"round{rnd}-check.txt").write_text(output)
        secs = round(time.time() - t0)
        status = "PASS" if check.returncode == 0 else "FAIL"
        print(f"round {rnd}: {status} in {secs}s, wrote {', '.join(written) or 'nothing'}", flush=True)
        if out.get("notes"):
            print(f"  notes: {out['notes'][:400]}", flush=True)
        if check.returncode == 0:
            print(f"log: {log_dir}")
            return 0

        messages += [
            {"role": "assistant", "content": content},
            {"role": "user", "content": (
                f"The check `{args.check}` failed. Output (last lines):\n```\n{tail(output)}\n```\n"
                "Fix the problems and return the complete corrected files."
            )},
        ]

    print(f"gave up after {args.max_rounds} rounds; log: {log_dir}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
