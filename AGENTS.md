# Commonshell: rules for agents

Pull requests only. Never commit or push directly to `main`: put every change on a branch, push it and open a pull request (`gh pr create`); it merges once CI passes. Run `scripts/install-git-hooks.sh` once per clone so git blocks commits and pushes to `main`; `.claude/settings.json` blocks them for Claude Code too.

The same rules as CLAUDE.md, for agents that read AGENTS.md.

Learning memory. Use the learnings recalled for this project, and search the memory graph for anything the task needs that they don't cover. Record each thing that worked, failed or was decided as soon as you know it (approach, outcome, why), not at the end: a session can close when it goes idle. Leave out `space` unless the whole team should reuse it (team) or it must stay on this machine (private).
