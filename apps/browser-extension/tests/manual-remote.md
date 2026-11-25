# Manual test: `cs test --target remote` across two computers

Automated with a stand-in Mac in `scripts/test-remote.sh` (cases pass, deny,
page_closed, tab_closed, forged, mcp_capture). These steps check the real thing: the
Commonshell app on one Mac, Chrome on another computer.

Setup: `sh scripts/build-extension.sh`, then on the second computer load
`apps/browser-extension` unpacked (chrome://extensions → Developer mode →
Load unpacked).

1. On the Mac, open Commonshell → Settings → Phone and copy the pairing code.
   **Expect:** a code starting `cs1.`.
2. In the other Chrome, click the Commonshell toolbar icon, paste the code,
   click Pair.
   **Expect:** "Paired with "<Mac name>"", and the Mac listed as `online`
   within a few seconds.
3. On the Mac: `cs test https://example.com --side tests/commonshell/<a test>.side --target remote`.
   **Expect:** it prints "Waiting for <browser name>…", and the other Chrome
   opens a page saying "Commonshell on "<Mac name>" wants to run the test …"
   and that the link is end-to-end encrypted.
4. Pick "New tab" and click Allow.
   **Expect:** the tab joins a purple "Commonshell test" group, the icon shows
   TEST, the steps run there, and the Mac reports pass. The tab stays.
5. Run it again and click Deny. **Expect:** the Mac fails at once with
   "denied the test run"; nothing attaches.
6. Run it again, Allow, and close the test tab mid-run. **Expect:** the Mac
   fails with "Chrome ended the test run: tab closed".
7. Run it again, Allow, and click Stop in the toolbar popup. **Expect:**
   "stopped by user" on the Mac.
8. Turn off Wi-Fi on the Chrome computer mid-run. **Expect:** the Mac fails
   ("link lost" or "the remote browser disconnected"); after Wi-Fi is back the
   popup shows the Mac `online` again within ~30 s.
9. In the popup, click Remove next to the Mac, then run step 3 again.
   **Expect:** the Mac says no browser is connected.
10. Pair again. From an agent with `cs mcp`, call `remote_browser`
    `{"action":"start","args":{"name":"Capture"}}` and click Allow on the
    other computer, then `screenshot`. **Expect:** the picture of that tab
    and a PNG path under the captures folder.
11. `record_start`, click around in the tab for ~10 s, then `record_stop`.
    **Expect:** an `.mp4` path that plays and shows those clicks. `stop`
    **expect:** the TEST badge goes away and the tab stays.
