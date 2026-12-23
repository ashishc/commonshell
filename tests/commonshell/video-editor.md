# Video Editor plugin: manual test cases

Spec: the request "a demo studio plugin for Commonshell: image / video scenes and recording
narration for a list of scenes, an extension end users install if needed", plus
`specs/commonshell-video-editor.md` (R-CLIP). Layout per option A in
`specs/ui/demo-studio-mockups.html`.

| Item | Requirement |
|---|---|
| S1 | The plugin isn't installed by default. Tools → Plugins… lists it with Install. |
| S2 | Once installed it appears in Tools and opens in its own window. Remove takes it out again. |
| S3 | A new project shows how to start. Images and videos can be added as scenes. |
| S4 | Each scene has a title and a script. The rail shows which scenes still need narration. |
| S5 | Record narration per scene: 3-2-1 count-in, a teleprompter over the picture, Space to stop. |
| S6 | R-CLIP: trim start and end, set speed. Length = (end − start) / speed. |
| S7 | Undo / redo (⌘Z, ⌘⇧Z). |
| S8 | Projects are saved as files and survive a reload. |
| S9 | Export MP4 (H.264 + AAC) at the chosen shape and quality. |
| S10 | R-TTS: make a scene's narration from its script with a Kokoro voice and speed. The one-time model download is explained (with its size) and asked first, with progress. It is kept like a recorded take, and Undo works. |
| S11 | R-TTS: narrate every scene that has a script but no narration, one after another, and stop it midway. |
| S12 | R-MCP: an open editor runs agents' export and preview jobs (`jobs/<id>.json`) for any project and shows a small indicator meanwhile. |

Targets: the Tools menu runs in the desktop harness
(`apps/desktop/tests/harness/knowledge.html?show=titlebar`, Vite on :1420). The editor runs
on the development host: `CS_PLUGIN_DATA=<empty dir> node plugins/dev-host.mjs` (:8977; the .side file uses :8978, and VE-5
needs `CS_TTS_READY=1` or it stops at the one-time voice download dialog; its text-to-speech is a
stand-in that "downloads" in ~2 s and beeps once per word, 0.4 s a word at 1×),
with fixtures in `tests/commonshell/fixtures/video-editor/` (the .side file's upload paths start with `<repo>`: replace it with the absolute path of your checkout before running).

## PLUG-1 Install from Tools → Plugins (S1, S2)

| # | Action | Expected | Checked |
|---|---|---|---|
| 1 | Open the title bar harness, click Tools | The menu has "Plugins…"; no "Video Editor" row | ok (tests/plugins.side) |
| 2 | Click Plugins… | The Plugins dialog lists Video Editor with Install | |
| 3 | Click Install | The row shows Open and Remove | |
| 4 | Close the dialog, open Tools | A "Video Editor" row is under This computer | |
| 5 | Click it | The plugin window opens (`plugin_open` with the id) | |

## PLUG-2 Remove asks first (S2)

| # | Action | Expected | Checked |
|---|---|---|---|
| 1 | In Plugins…, with Video Editor installed, click Remove | It asks, saying what you made stays on this computer | |
| 2 | Click Remove in the question | The row shows Install again | |

## VE-1 First run (S3)

| # | Action | Expected | Checked |
|---|---|---|---|
| 1 | Open the editor with an empty data folder | "Make a demo video in three steps" and Choose files… | |
| 2 | Choose an image and a 6 s video | Two scenes in the rail, "Image" and "Video" | |
| 3 | Look at the title bar | "2 scenes need narration" | |

## VE-2 Trim and speed (S6, S7)

| # | Action | Expected | Checked |
|---|---|---|---|
| 1 | Select the video scene | The clip bar shows a film strip with the start (0:00.0) and end (0:06.0) on the handles | |
| 2 | Double-click the start bubble, type 0:01.0, Enter; same for the end with 0:05.0 | Length 4.0 s | |
| 3 | Click 2× | Length 2.0 s (4.0 s at 2×) | |
| 4 | Type an end of 0:00.5 | Refused: "End must be after the start…", length unchanged | |
| 5 | Press ⌘Z | Length 4.0 s (speed back to 1×) | |
| 6 | Press ⌘⇧Z | Length 2.0 s again | |

## VE-3 Script, record, saved (S4, S5, S8)

| # | Action | Expected | Checked |
|---|---|---|---|
| 1 | Select the image scene, type a script | "N words · about X s to read" | |
| 2 | Click Record | 3-2-1 over the picture, then a red timer and the script highlighted as it goes | |
| 3 | Press Space after ~1.5 s | "Take 1 saved", the scene's pill shows its length | |
| 4 | Look at the title bar | "1 scene needs narration" | |
| 5 | Reload the page | The same two scenes, script and narration | |

## VE-4 Export (S9)

| # | Action | Expected | Checked |
|---|---|---|---|
| 1 | Click Export MP4, choose 720p, Export | A progress bar, then "Exported" with a player | |
| 2 | ffprobe the file in exports/ | H.264 1280×720 and AAC, as long as the timeline | |

## VE-5 Narration from the script (S10)

| # | Action | Expected | Checked |
|---|---|---|---|
| 1 | Fresh data folder; select the image scene with an empty script | Under Record: "Or use a voice", a voice and a speed picker; "Make narration from script" is greyed with "Write a script first" | |
| 2 | Type a 12-word script | The button turns on | |
| 3 | Pick Emma (British English · women), 1×, click the button | A question: the voice model (Kokoro, 92 MB) downloads once and runs on this computer; Cancel and Download 92 MB | |
| 4 | Click Cancel | Nothing downloads (`__host/tts/status` still not downloading) | |
| 5 | Click the button again, then Download | A bar with "Downloading… N MB of 92 MB", then the dialog closes by itself | |
| 6 | Wait | "Narration made · 4.8 s" with Undo; the wave fills in; "Emma voice · 4.8 s"; the button now says "Make it again from script" | |
| 7 | Look at project.json | narration has `source: "tts"`, `voice: "bf_emma"`, `speed: 1`, file `narration/<scene>-tts1.wav`; the project has `voice: "bf_emma"` | |
| 8 | Choose 1.5×, click Make it again | "Narration made · 3.2 s"; "1 earlier take kept" | |
| 9 | Click Undo in the toast | Back to the 4.8 s narration, no earlier takes | |
| 10 | Reload | The voice picker still shows Emma | |
| 11 | Paste a script of more than 5000 letters, click the button | "This script is too long to speak in one go…", nothing changes | |
| 12 | In the desktop app with no network, on first use click Download | A plain error in the dialog ("The download stopped: …") and Try again | |

## VE-6 Narrate all scenes (S11)

| # | Action | Expected | Checked |
|---|---|---|---|
| 1 | With 3 scenes without narration, 2 of them with scripts, click "3 scenes need narration" in the title bar | A menu lists the 3 scenes ("has a script" / "no script") and "Narrate 2 scenes from the script" with the voice name | |
| 2 | Click a scene in the menu | That scene is selected | |
| 3 | Open the menu again, click Narrate 2 scenes | The pill shows "Narrating 1 of 2…" with Stop, then "Narrating 2 of 2…", then "2 scenes narrated" with Undo all; the scene without a script is skipped | |
| 4 | Click Undo all | Both narrations are gone | |
| 5 | Start it again and click Stop during the first scene | "Stopped · 0 narrated"; nothing added | |

## VE-7 Agents' jobs (S12)

Write the job files by hand (or through `cs mcp`) into `<data>/jobs/`, with `state: "queued"`.

| # | Action | Expected | Checked |
|---|---|---|---|
| 1 | Job `{kind:"export", project:<id>, args:{height:720, name:"agent test"}}` | Within 2 s the title bar shows "Exporting for an agent… N%"; the job goes running with `progress` 0..1 rising in ~10 % steps, then `done` with `result {file:"projects/<id>/exports/agent-test.mp4", bytes, duration}`; the indicator goes | |
| 2 | ffprobe the file | H.264 1280×720 + AAC, duration ≈ `result.duration` | |
| 3 | The same job again (new id) | `failed`, error "an export with that name exists" | |
| 4 | Again with `overwrite: true` | `done`, the file is replaced | |
| 5 | Job `{kind:"preview", project:<id>, args:{time:7.5}}` | `done`, `result.file` = `projects/<id>/previews/7.5.png`, 640×360, the same frame the export shows at 7.5 s | |
| 6 | Job for a project that isn't open (another id) | It runs too; the open project doesn't change | |
| 7 | Job with `project:"nope"` | `failed`, "there is no project with id nope" | |
| 8 | Job with `kind:"narrate"` | Left alone (cs runs those) | |
| 9 | Close the editor while an export job runs, reopen it a minute later | The job is taken over and finishes | |

## VE-8 Play any clip at any time
Spec: user request 2026-12-17 ("allow users to play any clip at any time").
1. Stopped, hover scene 4, press its round play button → scene 4 plays from its start; the button shows Stop. ✓ (Playwright /tmp/ve-play/play.mjs)
2. While playing, click scene 7 in the rail → playback jumps to scene 7 and keeps playing. ✓
3. While playing, click the middle of scene 2 in the bottom strip → playback continues from that point of scene 2 (timer ~0:04 of 0:07). ✓
4. Play all (Shift+P), then click scene 9 → still Play all, timer shows the whole-film time (1:06.7 / 1:12.5). ✓
5. Press the playing card's Stop button → playback stops. ✓
6. Stopped, click a card → it is only selected, nothing plays. ✓
Arrow keys while playing also jump to the next or previous scene.

## VE-9 Record the screen and get scenes to narrate
Spec: user request 2026-12-17 ("screen record the video and automatically create scenes from it which end user can narrate over").
1. Press "+ Add scene" → "Record screen" (or "Record screen" on the welcome page) → the system picker asks for a screen or window; the bar shows "● Recording screen 0:00" with New scene here, Stop, Discard. ✓ (Playwright /tmp/ve-play/screen.mjs, fake screen)
2. Use the app being demoed; the page changes at 3 s and 6.5 s. Press M (or "New scene here") at 9 s → toast "Scene 4 starts here". ✓
3. Press Stop (or Esc, or the system's stop-sharing control) → "Making scenes from your recording… N%", then toast "Made 4 scenes from your recording. Narrate each one." with Undo. ✓
4. The new scenes Screen 1–4 are trims of one recording file: 0–3.03, 3.03–6.53, 6.53–9.02, 9.02–11.6 s, each "No narration". ✓
5. Each new scene can be narrated (Record or Make narration from script) like any other scene. (covered by VE-3/VE-5)
6. Discard → nothing is added, toast "Screen recording discarded".
In the Mac app, macOS asks once for Screen Recording permission (System Settings → Privacy & Security → Screen Recording).

## VE-10 One Add button: files, screen recording or blank, with each scene's own thumbnail

1. Empty project → the welcome page offers "Add images, clips or pages…", "Record screen" and "Blank scene". ✓
2. Press "Blank scene" → one scene. ✓
3. Press "+ Add scene" under the scenes → a menu "Add a scene" with "Images or video clips…", "Record screen" and "Blank scene"; Esc closes it. ✓
4. "+ Add scene" → "Record screen", stop it → "Made 3 scenes from your recording", and each card's thumbnail is a frame from inside that scene (red, yellow, blue in the fixture), not the recording's first frame. ✓

(Playwright /tmp/ve-add/t.mjs against the dev host with CS_SCREEN=native SCREEN_FIXTURE=<3-colour mov>, 2026-12-18: 6 PASS, no page errors.)

## VE-11 Play all in full screen

1. A project with an image and a video scene; hover the preview → a "Full screen (F)" button at its bottom right. ✓
2. The bar has a full-screen button next to "Play all" ("Play all in full screen") → the preview fills the screen and Play all starts from scene 1. ✓
3. Play all moves on to the next scene and stays in full screen. ✓
4. In full screen, moving the pointer shows Stop and "Exit full screen"; after about 2 s without moving they fade out and the pointer hides. ✓
5. "Exit full screen" (or Esc) leaves full screen; Esc doesn't stop playback while in full screen. ✓ (button; Esc is the browser's own)
6. F toggles full screen when not typing. ✓

(Playwright /tmp/ve-fs/t.mjs against the dev host, 2026-12-19: 12 PASS, no page errors.)

## VE-12 Hot reload: changes show up without restarting the app

1. `cs plugin dev plugins/commonshell-video-editor` → "Installed Video Editor … Watching it". ✓
2. Save a file in the folder → within about a second, "Reinstalled Video Editor …", and the installed copy has the change. ✓
3. Break plugin.json → "Not installed: … is not valid", and the installed copy is left as it was. ✓
4. With the Video Editor open in the app (as a panel or in its own window), the reinstall reloads it by itself: the project and the selected scene come back, and unsaved edits are saved first. (Reload hook checked on the dev host with /tmp/ve-fs/hr.mjs: 3 PASS. Not yet checked inside the app.)
5. While recording narration or the screen, or while making narration, the editor isn't reloaded; a toast says to reopen it when done.

## VE-13 Drag the bar under the preview to set its height

1. Drag the bar under the preview up 150 px → the preview is 150 px shorter and the script area gets the space. ✓
2. Drag it far down → it stops so the script (at least ~90 px) and the timeline stay on screen. ✓
3. Focus the bar: ↑/↓ change the height by 20 px (Shift: 80), Home/End go to the smallest/largest, Enter or Esc reset. Space on it doesn't start recording. ✓
4. Reopen the editor → the height is kept. Double-click the bar → the preview fills the space again. ✓
5. A smaller window keeps the timeline on screen. ✓

(Playwright /tmp/ve-fs/split.mjs on the dev host, 2026-12-19: 7 PASS; VE-11 and hot-reload checks still pass.)

## VE-14 Clip box: playhead, click to seek, Play clip

1. Open a video scene → a playhead sits on the film strip at the clip start. ✓
2. Click the middle of the strip → the preview shows that moment and the playhead moves there. ✓
3. Press Play clip → the clip plays from its start with the playhead moving; the button reads Stop. ✓
4. At the clip end it stops by itself and the playhead is at the end. ✓
5. Double-click a handle bubble, type a time, Enter → the handle moves; a bad time is refused with a toast; Esc keeps the old time. One undo takes back one edit. ✓

(Playwright clip.mjs and tags.mjs, 2026-12-19: 8 + 12 PASS.)

## VE-15 HTML page with CSS animation as a scene

1. Add `anim.html` (a page with `@keyframes`) → a scene labelled HTML with a thumbnail; "Show for" is the animation's length plus 1 s (3.5 s). ✓
2. The preview shows the page as a picture; a script in the page did not run (background stays dark). ✓
3. Press Play → the picture animates (title fades in, bar grows, caption appears). ✓
4. Export MP4 → 1920×1080 H.264, 3.5 s; frames at 0.2 s, 1.2 s and 3.2 s show the animation at those moments. ✓
5. Only CSS animations play; scripts, iframes and outside links are dropped. Said in the length chip's tooltip. ✓

(Playwright html.mjs: 8 PASS; exp.mjs export checked with ffprobe and three frames. Not yet checked inside the app.)

## VE-16 A long narration holds the scene until it ends

1. A 1 s clip with 6 s of narration → the scene is 6.8 s (0.3 s lead-in + narration + 0.5 s tail). ✓
2. Play all: at 3.5 s and 6.0 s it is still on scene 1 (the clip holds its last frame); at 7.5 s it is on scene 2. ✓
3. If the narration's audio is still playing when the planned time is up (slow start), it waits for it, up to 3 s more. ✓
4. Export uses the same lengths. ✓ (by the same model)

(Playwright nar.mjs, 2026-12-19: 5 PASS.)
