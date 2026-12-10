# Release checklist (run per release, on the release artifact, clean profile)

- [ ] CI green on `main` (all required checks). A red `main` blocks any release.
- [ ] Fresh install on a clean macOS profile: app launches, no crash, no console/main-process errors.
- [ ] No Claude Code CLI installed → clear, helpful empty state (not a crash / blank screen). CLI present but old → version warning.
- [ ] First-run happy path: open a project, send a prompt/task, see output, close and reopen — work/memory still there.
- [ ] Settings: change every setting, quit, relaunch — every setting persisted.
- [ ] Learning-memory: write a memory, restart, memory is recalled/surfaced; corrupt/empty memory file does not crash the app.
- [ ] Agent tasks: start, cancel, and a task that fails — UI shows failure, app stays usable.
- [ ] Plugin: install/enable/disable; a broken plugin fails gracefully.
- [ ] Offline / local-first: disable network — core flows still work; no network calls to unexpected hosts.
- [ ] Upgrade: install new version over old version with real user data — settings and memory migrate, nothing lost.
- [ ] PWA: install, offline load, update prompt behaves, same critical path in Chromium.
- [ ] Accessibility/legibility spot-check at default and small window sizes, dark/light mode.
- [ ] Release notes written; known issues documented, not hidden.
- [ ] Rollback artifact: previous version + SHA downloadable and linked from the release notes. Record last-known-good (version, build, SHA) before shipping.
