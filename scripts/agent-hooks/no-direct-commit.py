#!/usr/bin/env python3
"""Claude Code PreToolUse hook (Bash): rejects `git commit` on main and
`git push` to main. Every change goes on a branch and lands through a pull
request. Exit 2 blocks the call and shows the reason to the agent.

Reads the hook's JSON on stdin: {"tool_input": {"command": ...}, "cwd": ...}.
The repo's git hooks (scripts/git-hooks) are the backstop for anything this
misses, such as a commit made by a script the agent runs.
"""
import json
import os
import shlex
import subprocess
import sys

PROTECTED = {"main", "master"}
SEPARATORS = {";", "&&", "||", "|", "&", "\n", "(", ")"}
# git options placed before the subcommand that take a value.
GIT_OPTS_WITH_VALUE = {"-c", "--git-dir", "--work-tree", "--namespace", "--exec-path"}
HOW = (
    "Every change goes through a pull request: never commit or push to main directly.\n"
    "  git switch -c <topic-branch>   (uncommitted changes come along)\n"
    "  git commit ... && git push -u origin <topic-branch>\n"
    "  gh pr create"
)


def branch(cwd):
    try:
        out = subprocess.run(
            ["git", "-C", cwd, "symbolic-ref", "--short", "-q", "HEAD"],
            capture_output=True, text=True, timeout=5,
        )
        return out.stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def commands(line):
    """Simple commands in a shell line, as word lists."""
    lex = shlex.shlex(line, posix=True, punctuation_chars=";&|()")
    lex.whitespace_split = True
    lex.commenters = ""
    cmd = []
    for tok in lex:
        if tok in SEPARATORS or set(tok) <= set(";&|()"):
            if cmd:
                yield cmd
            cmd = []
        else:
            cmd.append(tok)
    if cmd:
        yield cmd


def protected_ref(ref, current):
    ref = ref.lstrip("+")
    if ref.startswith("refs/heads/"):
        ref = ref[len("refs/heads/"):]
    if ref == "HEAD":
        ref = current
    return ref in PROTECTED


def check(line, cwd):
    """The reason to block `line`, or None."""
    switched = {}  # dir -> branch made earlier in the line (git switch -c / checkout -b)
    for words in commands(line.replace("\n", " ; ")):
        while words and "=" in words[0] and not words[0].startswith("-"):
            words = words[1:]  # FOO=bar git ...
        if not words:
            continue
        if words[0] == "cd" and len(words) > 1:
            cwd = os.path.join(cwd, os.path.expanduser(words[1]))
            continue
        if os.path.basename(words[0]) != "git":
            continue
        where, i = cwd, 1
        while i < len(words) and words[i].startswith("-"):
            if words[i] == "-C" and i + 1 < len(words):
                where = os.path.join(where, os.path.expanduser(words[i + 1]))
                i += 2
            elif words[i] in GIT_OPTS_WITH_VALUE:
                i += 2
            else:
                i += 1
        if i >= len(words):
            continue
        sub, args = words[i], words[i + 1:]
        current = switched.get(os.path.normpath(where)) or branch(where)
        if sub in ("switch", "checkout"):
            for flag in ("-c", "-C", "-b", "-B", "--create", "--force-create"):
                if flag in args and args.index(flag) + 1 < len(args):
                    switched[os.path.normpath(where)] = args[args.index(flag) + 1]
            continue
        if sub == "commit" and current in PROTECTED:
            return f"Blocked: `git commit` on {current}."
        if sub == "push":
            if any(a in ("--all", "--mirror") for a in args):
                return "Blocked: `git push --all/--mirror` would push main."
            positional = [a for a in args if not a.startswith("-")]
            refspecs = positional[1:]
            if not refspecs and current in PROTECTED:
                return f"Blocked: `git push` from {current} pushes to main."
            for spec in refspecs:
                src, _, dst = spec.partition(":")
                if protected_ref(dst or src, current):
                    return f"Blocked: `git push` to {(dst or src).lstrip('+')}."
    return None


def main():
    try:
        data = json.load(sys.stdin)
    except ValueError:
        return 0
    line = (data.get("tool_input") or {}).get("command") or ""
    if "git" not in line:
        return 0
    cwd = data.get("cwd") or os.getcwd()
    try:
        reason = check(line, cwd)
    except ValueError:  # unbalanced quotes: let the shell (and the git hooks) decide
        return 0
    if reason:
        print(f"{reason}\n{HOW}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
