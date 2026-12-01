# Team memory sharing between a Mac and a Windows PC

Run on 2026-11-23 between the Mac and the Windows 11 PC (`ssh winpc`), with Commonshell 0.1.3
on both. Cases 1–11 use throwaway profiles (`COMMONSHELL_HOME` and `CS_MEMORY_HOME` set to temp
folders) in a throwaway team, so that removals and leaves don't touch a real team. Cases 12–15 use
the real apps and the real team (Fire), and only add learnings.

| # | Steps | Expected | Result |
|---|---|---|---|
| 1 | Mac: `cs team create`, then `cs team invite`. PC: `cs team join --as "PC Tester" <link>` | PC joins as a member; both machines list 2 members | Pass |
| 2 | Record one team learning of each kind (failed with why and instead, decision, worked, environment) on each machine, then `cs team sync` | Each machine has all 4 learnings, with authors and the why/instead text | Pass (the PC syncs to the Mac only while the Mac is online, via `cs team listen` or the app) |
| 3 | Record a private note on each machine, then sync | Private notes stay on their own machine | Pass |
| 4 | PC: record `C:\Users\x\demo`, then sync | The Mac shows the backslashes unchanged | Pass |
| 5 | PC: record a learning with `--supersedes <Mac learning id>`, then sync | Both machines rank the Mac learning as older | **Fail on the Mac.** The PC marks it older, but the Mac doesn't: supersedes, grades and served counts (the shared learning log) are never sent in team sync. This affects every platform, not just Windows |
| 6 | As a member, the PC tries `team invite`, `team rename` and `team remove` | Each is refused with "only an admin can …" | Pass |
| 7 | Mac: `cs team role "PC Tester" admin`. Then PC: `cs team rename`, then sync | The PC becomes admin, and the new name shows on the Mac | Pass |
| 8 | With the PC online (`cs team listen`), Mac runs `cs team sync`; PC admin invites Carol, who joins from a third profile on the Mac | Mac→PC sync works; Carol joins and receives the 6 team learnings | Pass |
| 9 | PC: `cs library add` a folder with `sub\retry.rs`. Mac: `library sync`, `search`, `read`, `pull` | The Mac finds `pcsrc/sub/retry.rs`; the pull writes `sub/retry.rs` byte for byte (CRLF kept) | Pass |
| 10 | Mac: `library add` a git folder (with `node_modules` ignored); PC uses search, read and pull; then Mac runs `library remove` | The PC gets 2 files (no `node_modules`); after the remove, the collection is gone on both | Pass. Fixed along the way: "N chunk(s) searchable" still counted the removed files |
| 11 | PC: `team backup on <folder>`, `backup now`, `backup key`. Mac (fresh profile): `team restore --key … <folder>` | The Mac restores the 6 team learnings and none of the private notes | Pass |
| 12 | Mac: `team remove "PC Tester"`. PC: record a team learning, then sync | The Mac refuses the PC ("you are not a member"); the learning never arrives | Pass. The removed PC isn't told, though, and still lists itself as a member (same on every platform) |
| 13 | Carol: `team leave` | Carol is marked as left and keeps her learnings | Pass. Other members still list Carol until she syncs again, which she no longer does |
| 14 | Real apps: PC records a team learning in Fire, and nobody runs a sync | It reaches the Mac app on its own, with author "Ashish (Windows)" | Pass (about 30 s) |
| 15 | PC: `cs memory recall` in the repo | The digest includes the Mac's team learning | Pass |
| 16 | Windows app: Ctrl+, → Settings → Team, then Sync now | Fire shows 2 members ("you're an admin"); Sync now reports "Synced · 0 new learnings"; the text says "this PC" | Pass |
