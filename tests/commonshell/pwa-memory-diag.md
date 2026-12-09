# Phone web app: Memory / Token use diagnostics (manual cases)

Run against a stand-in Mac (`crates/cs-web/examples/diag_mac.rs`, temporary) with the built dist-pwa served on 127.0.0.1.

1. New Mac (has `client_log`), all calls fast and OK.
   Pair, open Apps → Memory. Expected: Memory screen loads (no "Couldn't read" error, no endless spinner).
   Open Token use. Expected: usage screen loads.
   Expected on phone: localStorage `cs.diag.log` has `load knowledge (summary)` and `load usage (...)` lines with ISO `t`, `ms`, `ok:true`.
   Expected on Mac: `pwa-diag.jsonl` gets those lines tagged with build/page/device.
2. Old Mac (`client_log` "is not available from a phone"), knowledge fails.
   Expected: screen shows "Couldn't read what the agents learned: test Mac: knowledge failed on purpose (ledger locked)".
   Expected on phone: a line with `ok:false` and that exact `err`.
   Expected on Mac: goal "PWA diagnostics" with task "Memory/token load logs from the phone" whose context holds the error line.
3. Old Mac, knowledge takes 3.5 s then succeeds.
   Expected: Memory loads; phone line has ms ≥ 3000; task context on the Mac holds it.
4. Old Mac, everything fast and OK.
   Expected: Memory loads; no "PWA diagnostics" goal is created on the Mac (only failures/slowness are sent to older Macs).
