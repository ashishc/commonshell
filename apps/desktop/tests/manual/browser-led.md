# Browser in-use light: manual test cases

Run against the test bridge (HOME a short temp folder, so it has its own live socket and
shared browser). Live run events go to the bridge's `live.sock`, as `cs test` sends them.

1. Open the app. The Browser button in the title bar has no light (nothing uses the
   microbrowser).
2. A test run starts (run_start). A green light shows on the Browser button and pulses;
   its tooltip says the microbrowser is in use.
3. The run ends (run_end). The light goes off again (no shared browser is open).
4. Open the shared browser by hand (Browser → enter an address → Open), then close the
   Microbrowser panel. The light stays on, steady (not pulsing): the browser is still open.
5. Close the shared browser (its last tab). Within a few seconds the light goes off.

Automated in browser-led.side, each case on a page of its own (every `cs test` opens a new
browser), with no fixed pauses:

- 1 waits for the first answer to the app's browser status check (the bridge counts them
  on `<html data-browse-checks>`), then checks there is no light.
- 4 and 5 open the app again and wait for the light (on, then gone); the app checks every
  3 seconds.
