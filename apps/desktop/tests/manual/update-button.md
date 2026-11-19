# Update button: manual test cases

Run against the test bridge (`SERVE=1 scripts/test-update-ui.sh`, port 4880). The bridge
fakes the updater: opening the app with `?update=<version>&notes=<text>` makes the update
check offer that version; installing streams four progress steps, and the restart reloads
the page without the offer (as if the new version were running). Automated version:
`update-button.side` (A to D; E needs a working agent session, so it stays manual).

## A. No update: no button

1. Open `http://127.0.0.1:4880/`. Wait about 6 seconds (the first check runs 5 seconds
   after launch). The title bar shows Settings at its right end and no Update button.

## B. An update is offered soon after launch

2. Open `http://127.0.0.1:4880/?update=9.9.9&notes=Faster%20startup`.
3. Within about 6 seconds an accent (filled) button "Update to 9.9.9" appears in the top
   title bar row, at the right end, after the Settings button.
4. Hover it. The tooltip says "Install version 9.9.9 and restart", then "What's new:" and
   "Faster startup".
5. The session tab row below has no Update button.

## C. Settings → About still offers it

6. Open Settings → About. The "Software update" card says "Version 9.9.9 is ready…",
   shows the notes "Faster startup" and an "Install 9.9.9 and restart" button. Close Settings.

## D. Installing downloads and restarts

7. Click "Update to 9.9.9" (no session is working, so it installs on the first click).
8. The button turns into "Downloading 0%", then counts up (25%, 50%, 75%, 100%) and is
   disabled while it downloads.
9. The app restarts: the page reloads with `?updated=1` and no Update button shows
   (the new version is running and nothing newer is offered).

## E. A working session asks for a second click

10. Open `?update=9.9.9` again, start a session and send it a prompt so it is working
    (tab LED pulses). Click "Update to 9.9.9". The button changes to "Restart to update"
    and its tooltip says working sessions stop and reopen after the restart. Nothing
    downloads yet. A second click installs as in D.
