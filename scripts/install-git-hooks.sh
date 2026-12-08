#!/bin/sh
# Points this clone (and its worktrees) at the repo's git hooks, which block
# commits and pushes to main: every change goes through a pull request.
set -e
cd "$(dirname "$0")/.."
chmod +x scripts/git-hooks/*
git config core.hooksPath scripts/git-hooks
echo "git hooks installed: commits and pushes to main are blocked"
