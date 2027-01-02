# Manual test: the Browser Link across two computers

Automated in `scripts/test-remote.sh` (cases pass, deny, page_closed,
tab_closed, forged, mcp, access, new_code), with the extension in a throwaway Chrome
on the same computer. These steps check the real thing: Chrome on one
computer, the agent or `cs` on another.

Setup: on the Chrome computer load `apps/browser-extension` unpacked
(chrome://extensions → Developer mode → Load unpacked).

1. Click the extension's toolbar icon.
   **Expect:** a connection code starting `csb1.`, "online" within a few
   seconds, the Claude Code and JSON setup with that code in it, and the list
   of tools.
2. On the other computer: `claude mcp add commonshell-browser -e COMMONSHELL_BROWSER_CODE=<code> -- node <repo>/apps/browser-mcp/server.mjs`
   (or `npx -y commonshell-browser-mcp` once published), and ask Claude to
   open https://example.com in the browser.
   **Expect:** in Chrome an Allow page: ""claude-code" wants to run …", saying
   the link is end-to-end encrypted.
3. Pick "New tab" and click Allow. **Expect:** the icon shows TEST, the
   debugging bar shows, and Claude reports the page title.
4. Ask for a screenshot, then "record a video while you scroll the page".
   **Expect:** the picture in Claude; an MP4 path that plays.
5. Ask it to stop. **Expect:** the USE badge goes; the tab stays.
6. `cs test https://example.com --side <a test>.side --target remote --browser <code>`.
   **Expect:** "Waiting for Chrome on …", Allow page, the test passes.
7. Run it again and click Deny. **Expect:** "denied the test run"; nothing
   attaches.
8. Run it again, Allow, then close the tab mid-run. **Expect:** "Chrome ended
   the test run: tab closed". Again with Stop in the popup: "stopped by user".
9. Turn off Wi-Fi on the Chrome computer mid-run. **Expect:** the run fails
   ("link to the browser dropped"); after Wi-Fi is back the popup shows
   online again within ~30 s and a new run works with the same code.
10. Click New code, then run step 6 with the old code. **Expect:** "wrong
    connection code"; the new code works.
11. In the popup, set Allowed sites to `example.com` and Save, then ask the
    agent to open https://wikipedia.org. **Expect:** refused, naming the
    allowed sites; the Allow page also lists them.
12. Tick Full access (at your own risk) and ask the agent for this site's
    cookies with browser_cdp Network.getCookies. **Expect:** refused before
    ticking, answered after; the Allow page shows the red Full access line.
13. Run `cs test --side <file> --target remote --browser <code>` and open the
    popup while it runs. **Expect:** "Test" lists the .side's steps, the
    current one highlighted, each turning green (or red with its error);
    afterwards "passed" or "failed", and Usage counts one more test.
14. During an agent session, click Record in the popup, fill a form in the
    test tab and click Stop recording. **Expect:** Recorded steps lists
    `type`/`click` steps with `id=`/`name=` locators (a password shows as
    `${PASSWORD}`); the agent's browser_get_recording returns them; Copy as
    .side gives a test that `cs test --side` runs.
15. Open the Research link. **Expect:** the token-cost paper on
    commonshell.com opens in a new tab.
16. Run a test with "Do not show the working tab (Headless run)" unticked,
    then ticked. **Expect:** unticked, the test tab comes to the front with a
    banner naming each step, which goes when it ends; ticked, it runs in a
    background tab with no banner, and still passes. Both ways the toolbar
    icon pulses amber with a USE badge during the run, then goes back.
17. After a test, open the popup's Commands tab (it is there only once a
    command has run) and click the steps. **Expect:** the editor opens
    with every step marked ✓/✗ (errors under failed ones). Change a target,
    add a step, delete one and click Undo, Alt+↓ to move one, ⌘S. **Expect:**
    each works; the download is `<test-name>.side` and `cs test --side` runs it.
18. Record steps, click Edit steps, fix one. **Expect:** browser_get_recording
    returns the fixed steps.
19. Open the popup. Under "Where does your agent run?" pick **On this
    computer**. **Expect:** at once a new code; the chip says "Waiting for
    Commonshell". Run `cs test --side … --target remote --browser <code>`:
    it connects and passes with no internet relay. Open the
    Commonshell app, or run `cs relay`: **Expect:** the chip says Ready.
20. Pick **Anywhere, through my relay**, put in a relay you host
    (`iroh-relay --config-path relay.toml`, steps under "How to host a
    relay") and click Use. **Expect:** used at once (no wait), a new code
    naming it; `cs test` and the agent connect through it. With a relay
    that doesn't answer: **Expect:** it stays chosen, the chip says "Relay
    not answering" with "Use the public relay".
21. Pick the public relay. **Expect:** your relay stays saved ("Saved; not
    in use."); picking My relay again uses it in one click. **Remove my
    relay** forgets it and goes back to the public relay.
