# Files panel: only this session's files

**Spec (user request, 2026-11-19):** "In commonshell files only show files referred or touched by this session only."

- **S1:** The Files panel lists only files this session read, edited, wrote or created, or referred to (a path named in a prompt or a tool call that is a file in the session folder). Never the rest of the folder, and there is no "All files / This session" toggle any more.
- **S2:** They show as a tree grouped by folder. Files touched outside the session folder are grouped at the end, read only.
- **S3:** Search by name or by contents searches only those files.
- **S4:** New file and upload still work, and what they make is listed from then on (also after a rename). There is no New folder button, since an empty folder would never show.
- **S5:** With nothing touched, a clear empty state says "Nothing touched yet in this session". A shell tab (no conversation) shows it too, and still lists what is made or uploaded there.
- **S6:** It works for Claude Code tabs and for ACP agents such as Kiro (tool calls named by title, with `_kind`), and the phone's Files view (`layout="phone"`) is the same component.

Fixtures: `npx vite --host 127.0.0.1 --port <free>` in apps/desktop. Phone Files view: `/tests/harness/phone.html` at 420x860, then tap Files (`phone-view-files`). The fake session touched `server/session.ts` (read, edited, git M), `docs/cookies.md` (written, git ??), `public/logo.png` (read), `server/old.ts` (edited, now deleted), `package.json` (read) and mentioned `README.md`. The fake folder also holds `node_modules/left-pad/index.js`, which the session never touched. `?nofiles=1` makes a session that touched nothing. Backend: `cargo test -p cs-session --lib files::` and `the_files_panel_lists_only`.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| FT-1 | S1, S2 | Open the phone harness and tap Files. | A tree shows folders `docs`, `public`, `server`, then files `package.json` and `README.md`. There is no `node_modules` folder and no "All files"/"This session" segment (`files-mode-*` absent). A line reads "6 files touched in this session". |
| FT-2 | S2 | Look at `server`. | It is open and holds `old.ts` (struck through, D) and `session.ts` (M). `docs/cookies.md` shows U. Each file row's tooltip says what was done (strongest first, for example "edited, read"); README.md says "mentioned". |
| FT-3 | S2 | Tap the `server` folder row. | It closes and its files hide; tap again and they come back. |
| FT-4 | S3 | Type `module` in the search box (File names, then Contents). | Nothing is found: `node_modules/left-pad/index.js` contains "module" but the session never touched it. The note says "only this session's files are searched". |
| FT-5 | S3 | Search `secure` with Contents. | Two matches, in `docs/cookies.md` and `server/session.ts` (both touched). Tapping the `session.ts` one opens the file with the match selected. |
| FT-6 | S3 | Search `cookies` with File names. | `docs/cookies.md` is found. |
| FT-7 | S4 | Tap New file, enter `notes/todo.md`, Create. | The file opens. Back on the list, `notes` is a folder holding `todo.md`, and the count went up by one. |
| FT-8 | S4 | Upload a file (`files-upload-input`) named `hello.txt`. | It shows at the top level of the tree. A contents search for its text finds it. |
| FT-9 | S4 | Rename `notes/todo.md` to `done.md` (menu, Rename or move). | `notes/done.md` is listed; `todo.md` is gone. |
| FT-10 | S4 | Look at the toolbar. | New file, Upload and Refresh are there; New folder isn't. A folder's ⋯ menu offers "New file here" and "Upload here", not Rename or Delete. |
| FT-11 | S5 | Open `/tests/harness/phone.html?nofiles=1`, tap Files. | "Nothing touched yet in this session" (`files-empty`) shows, with a line explaining what will show up. No tree. |
| FT-12 | S5 | In that empty session, tap New file, make `first.md`. | The empty state goes and `first.md` is listed. |
| FT-13 | S6 | Rust: `files_named_in_prompts_and_tool_calls_count_when_in_the_folder`, `other_agents_calls_count_by_kind`, `the_files_panel_lists_only_what_the_session_touched_or_the_person_made`. | Pass: prompt mentions (`@src/a.rs`, `notes.md.`), a path in a Bash command, a Kiro-style `_kind` call, and made/uploaded/renamed files are listed; untouched files, files outside the folder named in a prompt, `.git/config` and file contents are not. A shell tab lists nothing until a file is made there. |
| FT-14 | S6 | Desktop app (manual, real Mac): open Files beside a Claude tab and beside a Kiro chat tab that read a file. | Both list only what their session touched. A shell tab shows the empty state. |
