# Plugins: Tools → Plugins

Spec: optional add-ons that the person installs only if they need them (the request for an
installable Video Editor). None is installed by default. Automated in `tests/plugins.side`
against the title bar harness (`tests/harness/knowledge.html?show=titlebar`, Vite on :1420),
whose `plugins_*` mocks are in `tests/harness/knowledge-fixtures.ts`.

| Item | Requirement |
|---|---|
| S1 | Tools has "Plugins…"; nothing is installed at first. |
| S2 | Plugins… lists the catalog with Install; once installed, Open and Remove. |
| S3 | An installed plugin appears under This Mac in Tools and opens inside Commonshell, as a view in the main window. |
| S5 | The view can pop the plugin out to its own window and close it; a plugin is open in one place at a time. It hides while a menu or dialog is open over it. |
| S4 | Remove asks first and says what you made stays on this computer. |

## PLUG-1 install, then open from Tools (S1, S2, S3)

| # | Action | Expected | Checked 2026-12-17 |
|---|---|---|---|
| 1 | Open the harness, click Tools | "Plugins…" row; no Video Editor row | ok |
| 2 | Click Plugins… | Dialog lists Video Editor with Install | ok |
| 3 | Click Install | Open and Remove appear | ok |
| 4 | Close, open Tools | "Video Editor" row, hint "plugin" | ok |
| 5 | Click it | the Video Editor view opens inside the window | ok (2026-12-17, re-checked) |

## PLUG-2 remove asks first (S4)

| # | Action | Expected | Checked 2026-12-17 |
|---|---|---|---|
| 1 | Install, then click Remove | A question: "…What you made with it stays on this computer." Open is still there | ok |
| 2 | Click Remove in the question | Install again, no Open | ok |

## PLUG-3 opens inside Commonshell, hides under menus, pops out (S3, S5)

| # | Action | Expected | Checked 2026-12-17 |
|---|---|---|---|
| 1 | Install, then Tools → Video Editor | A "Video Editor" view below the title bar; `plugin_embed` is called with the view's body size | ok |
| 2 | Open Tools over it | `plugin_embed_hide` (the native view would cover the menu) | ok |
| 3 | Close Tools | `plugin_embed` again at the same place | ok |
| 4 | Press "Open in its own window" | the view closes; `plugin_open` is called | ok |

## PLUG-4 already open in its own window (S5)

| # | Action | Expected | Checked 2026-12-17 |
|---|---|---|---|
| 1 | With the plugin open in its own window, Tools → Video Editor | "Video Editor is open in its own window." with Show that window / Show it here instead | ok |
| 2 | Show it here instead | `plugin_embed` with take; the message goes | ok |
| 3 | Press Close (×) | the view closes; `plugin_embed_close` is called | ok |
