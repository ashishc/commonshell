#!/usr/bin/env python3
"""Rename the project's old names to Commonshell, across the whole repository.

    python3 -I tools/rename-to-commonshell.py           # rename in place
    python3 -I tools/rename-to-commonshell.py --check   # only list what would change

Idempotent and deterministic: run it again on `main` after other branches merge
and it renames only what they brought in (a second run changes nothing). It works
on the files git tracks, in sorted order, and:

- moves paths with an old name (`crates/pf-core` -> `crates/cs-core`, the `pf`
  launcher -> `cs`, ...) with `git mv`;
- rewrites text: `pathfinder` / `Pathfinder` / `PATHFINDER` -> `commonshell` /
  `Commonshell` / `COMMONSHELL`; the `pf` name wherever it stands as a name of
  its own (`pf-core`, `pf_core`, `PF_*`, `--pf-*`, `pf.*` storage keys,
  `PfDevice`, `__pfLocate`, the `pf` command, `pf1.`, `pfkey1.`, `.pfbackup`) ->
  `cs`; `hindwise` -> `commonshell`; the name `kiyaan` -> `sam`. Words that
  merely contain the letters (`pdf`, `pfctl`, `Pfizer`, hashes) are left alone;
- ships `pf` as a deprecated alias of `cs` inside the app for one release;
- regenerates Cargo.lock with cargo and the npm lockfiles with npm.

Left alone, on purpose:
- lines containing the marker `rename:keep`, and files that contain
  `rename:keep-file` (compatibility code that must still read the old names);
- KEEP below: names of things outside this repository (GitHub, Cloudflare,
  Analite, the update feed old apps poll, the Docker stack holding the graph);
- `.git`, `target`, `node_modules`, `.claude` (except the tracked
  `.claude/settings.json`, whose hooks run a script this renames), lockfiles
  (regenerated instead) and binary files.

Stdlib only.
"""
import argparse
import os
import re
import shutil
import stat
import subprocess
import sys
from pathlib import Path

MARK = "rename:keep"
MARK_FILE = "rename:keep-file"

SKIP_PARTS = {".git", "target", "node_modules"}
# Tracked files under .claude/ that are part of the project, not local state.
CLAUDE_TRACKED = {".claude/settings.json"}
LOCKFILES = {"Cargo.lock", "package-lock.json", "npm-shrinkwrap.json", "yarn.lock", "pnpm-lock.yaml"}
SELF = "tools/rename-to-commonshell.py"

# (path regex or None for every file, pattern). Matches are protected from
# renaming. Paths are the ones after renaming.
KEEP = [
    # The GitHub repository.
    (None, r"github\.com[/:]ashishc/pathfinder"),
    # Cloudflare Pages project that serves app.commonshell.com.
    (None, r"pathfinder-app"),
    # Cloudflare R2 bucket and Worker, and the Docker Compose project whose
    # volumes hold the memory graph.
    (None, r"pathfinder-memory(?!-worker)"),
    # The update feed apps from 0.1.0 poll.
    (None, r"updates\.commonshell\.com/pathfinder/"),
    (None, r"\$BUCKET/pathfinder/"),
    # Analite site ids (the analytics history lives under them).
    (None, r"pathfinder-pwa"),
    (r"^apps/desktop/src-tauri/src/telemetry\.rs$", r"pathfinder-desktop"),
    (r"^tests/experiments/analite-dashboard\.side$", r"pathfinder-desktop"),
    # Analite's collector API: `pf` is the hit's platform field.
    (r"^apps/desktop/src-tauri/src/telemetry\.rs$", r'hit\["pf"\]'),
    (r"^apps/desktop/src/pwa/track\.ts$", r"\bpf: (?=string|surface)"),
    # The Mac bundle id until 2026-11-16, which the app migrates from.
    (r"^apps/desktop/src-tauri/src/lib\.rs$", r"dev\.pathfinder\.app"),
    # Folders and files on people's machines from before the earlier rename
    # (Pathfinder to Commonshell, the product name), which code still finds.
    (r"^crates/cs-team/src/backup\.rs$", r'"?Pathfinder backups"?'),
    (r"^scripts/release-mac\.sh$", r"pathfinder-updater\.key"),
    # The deprecated `pf` alias, bundled next to `cs`.
    (r"^apps/desktop/src-tauri/tauri\.conf\.json$", r'"resources/bin/pf": "bin/pf"'),
]

# Paths that move to a name of their own, not a mechanical rename.
MOVES = {
    "tests/commonshell/hindwise-settings.side": "tests/commonshell/settings-text-size.side",
}

LAUNCHER = "apps/desktop/src-tauri/resources/bin/cs"
ALIAS = "apps/desktop/src-tauri/resources/bin/pf"
ALIAS_BODY = """#!/bin/sh
# rename:keep-file
# `pf`, the old name of `cs` (Commonshell's command-line tool): kept for one
# release so hooks, MCP configs and links that still run `pf` keep working.
# Says so on stderr (stdout stays the tool's: MCP speaks JSON-RPC there), then
# runs `cs` next to it with the same arguments.
self=$0
while [ -L "$self" ]; do
  link=$(readlink "$self")
  case $link in
    /*) self=$link ;;
    *) self=$(dirname "$self")/$link ;;
  esac
done
here=$(cd "$(dirname "$self")" && pwd -P)
echo "pf is now cs: run cs instead (pf will be removed in a later release)" >&2
exec "$here/cs" "$@"
"""
# The alias as the tauri bundle config lists it, right after the launcher.
TAURI_CONF = "apps/desktop/src-tauri/tauri.conf.json"
TAURI_LAUNCHER = '"resources/bin/cs": "bin/cs"'
TAURI_ALIAS = '"resources/bin/pf": "bin/pf"'


def case_like(word: str, new: str) -> str:
    """`new` in the capitalisation of `word` (UPPER, Title, lower or CamelCase)."""
    if word.isupper():
        return new.upper()
    if word.islower():
        return new.lower()
    if word[0].isupper() and word[1:].islower():
        return new[0].upper() + new[1:].lower()
    # CamelCase (PathFinder): Commonshell's own CamelCase is CommonShell.
    return "CommonShell" if new.lower() == "commonshell" else new[0].upper() + new[1:].lower()


WORDS = [
    (re.compile(r"pathfinder", re.I), "commonshell"),
    (re.compile(r"hindwise", re.I), "commonshell"),
    (re.compile(r"kiyaan", re.I), "sam"),
]
# `pf` as a name of its own: not inside a longer word or a hash (no letter or
# digit before it, no lowercase letter or digit after it). An uppercase letter
# after it starts the next word of a CamelCase name (`PfDevice`, `__pfLocate`).
# A letter before it may be the end of an escape in a string (`"\\nPF_X"`).
START = r"(?:(?<![A-Za-z0-9])|(?<=\\[nrt]))"
PF = re.compile(START + r"(pf|Pf|PF)(?![a-z0-9])")
# Names made of `pf` and a suffix: the pairing code's prefix `pf1.`, the
# recovery key's `pfkey1.`, the `.pfbackup` files, `pfu-` test names.
PF1 = re.compile(START + r"(pf|PF)(?=1(?![A-Za-z0-9])|key\d|backup(?![a-z0-9])|u-)")
PF_TO = {"pf": "cs", "Pf": "Cs", "PF": "CS"}


def rename_text(s: str) -> str:
    for rx, new in WORDS:
        s = rx.sub(lambda m: case_like(m.group(0), new), s)
    s = PF1.sub(lambda m: PF_TO[m.group(1)], s)
    return PF.sub(lambda m: PF_TO[m.group(1)], s)


def keep_patterns(path: str):
    return [re.compile(p) for scope, p in KEEP if scope is None or re.search(scope, path)]


def rename_line(line: str, keeps) -> str:
    if MARK in line:
        return line
    held = []

    def hold(m):
        held.append(m.group(0))
        return f"\x00{len(held) - 1}\x00"

    for rx in keeps:
        line = rx.sub(hold, line)
    line = rename_text(line)
    return re.sub(r"\x00(\d+)\x00", lambda m: held[int(m.group(1))], line)


def git(root: Path, *args: str, capture=True) -> str:
    out = subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=capture, text=True)
    return out.stdout if capture else ""


def tracked(root: Path):
    out = subprocess.run(["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True).stdout
    files = sorted(f for f in out.decode().split("\0") if f)
    return [f for f in files if (root / f).is_file() or (root / f).is_symlink()]


def skipped(path: str) -> bool:
    parts = path.split("/")
    if SKIP_PARTS.intersection(parts):
        return True
    if parts[0] == ".claude" and path not in CLAUDE_TRACKED:
        return True
    return path == SELF


def read_text(p: Path):
    if p.is_symlink():
        return None
    data = p.read_bytes()
    if b"\0" in data:
        return None
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return None


def new_path(path: str) -> str:
    if path in MOVES:
        return MOVES[path]
    return "/".join(rename_text(part) for part in path.split("/"))


def move_paths(root: Path, check: bool, changes: list):
    for path in tracked(root):
        if skipped(path):
            continue
        text = read_text(root / path)
        if text is not None and MARK_FILE in text:
            continue
        dest = new_path(path)
        if dest == path:
            continue
        changes.append(f"move {path} -> {dest}")
        if check:
            continue
        if (root / dest).exists():
            sys.exit(f"cannot move {path}: {dest} already exists")
        (root / dest).parent.mkdir(parents=True, exist_ok=True)
        git(root, "mv", path, dest)
        # Drop folders the move emptied (crates/pf-core/src/...).
        d = (root / path).parent
        while d != root and d.is_dir() and not any(d.iterdir()):
            d.rmdir()
            d = d.parent


def rewrite_files(root: Path, check: bool, changes: list, lockfiles: set):
    for path in tracked(root):
        if skipped(path):
            continue
        p = root / path
        text = read_text(p)
        if text is None or MARK_FILE in text:
            continue
        if p.name in LOCKFILES:
            if any(rx.search(text) for rx, _ in WORDS) or PF.search(text):
                lockfiles.add(path)
            continue
        keeps = keep_patterns(path)
        new = "".join(rename_line(line, keeps) for line in text.splitlines(keepends=True))
        if new != text:
            n = sum(a != b for a, b in zip(text.splitlines(), new.splitlines()))
            changes.append(f"edit {path} ({n} lines)")
            if not check:
                with open(p, "w", encoding="utf-8", newline="") as f:
                    f.write(new)


def ensure_alias(root: Path, check: bool, changes: list):
    """The deprecated `pf` alias next to `cs`, and in the bundle config."""
    if not (root / LAUNCHER).exists():
        return
    alias = root / ALIAS
    if not alias.exists() or alias.read_text() != ALIAS_BODY:
        changes.append(f"write {ALIAS} (deprecated alias of cs)")
        if not check:
            alias.write_text(ALIAS_BODY)
            alias.chmod(alias.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
            git(root, "add", "--chmod=+x", ALIAS)
    conf = root / TAURI_CONF
    if conf.exists():
        text = conf.read_text()
        if TAURI_LAUNCHER in text and TAURI_ALIAS not in text:
            changes.append(f"edit {TAURI_CONF} (bundle the pf alias)")
            if not check:
                m = re.search(r"\n([ \t]*)" + re.escape(TAURI_LAUNCHER), text)
                indent = m.group(1) if m else "      "
                conf.write_text(text.replace(TAURI_LAUNCHER, f"{TAURI_LAUNCHER},\n{indent}{TAURI_ALIAS}", 1))


def regenerate_locks(root: Path, check: bool, changes: list, lockfiles: set):
    for path in sorted(lockfiles):
        changes.append(f"regenerate {path}")
        if check:
            continue
        where = (root / path).parent
        if Path(path).name == "Cargo.lock":
            # Resolves the renamed workspace crates without upgrading anything.
            subprocess.run(["cargo", "metadata", "--format-version", "1"],
                           cwd=where, check=True, stdout=subprocess.DEVNULL)
        elif Path(path).name == "package-lock.json":
            npm = shutil.which("npm") or sys.exit("npm is needed to regenerate " + path)
            subprocess.run([npm, "install", "--package-lock-only", "--ignore-scripts", "--no-audit", "--no-fund"],
                           cwd=where, check=True, stdout=subprocess.DEVNULL)
        else:
            sys.exit(f"don't know how to regenerate {path}")
        text = (root / path).read_text()
        left = [m.group(0) for rx, _ in WORDS for m in rx.finditer(text)]
        if left:
            sys.exit(f"{path} still has {left[:3]} after regenerating")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--check", action="store_true", help="list what would change; exit 1 if anything would")
    args = ap.parse_args()
    root = Path(git(Path(__file__).resolve().parent, "rev-parse", "--show-toplevel").strip())
    os.chdir(root)
    changes, lockfiles = [], set()
    move_paths(root, args.check, changes)
    rewrite_files(root, args.check, changes, lockfiles)
    ensure_alias(root, args.check, changes)
    if not args.check:
        # Cargo.lock names the crates, so it needs regenerating after the Cargo.toml edits.
        lock = root / "Cargo.lock"
        if lock.exists() and re.search(r'name = "pf-', lock.read_text()):
            lockfiles.add("Cargo.lock")
    regenerate_locks(root, args.check, changes, lockfiles)
    for c in changes:
        print(c)
    print(f"{len(changes)} change(s)" + (" needed" if args.check else ""))
    if args.check and changes:
        sys.exit(1)


if __name__ == "__main__":
    main()
