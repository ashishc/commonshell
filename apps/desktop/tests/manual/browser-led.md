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
