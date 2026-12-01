# No agent CLI banner

At start, the desktop app warns when neither Claude Code nor Kiro CLI is installed.
Harness: `tests/harness/no-agent.html` on the Vite server (:1420). `?claude` / `?kiro`
install that CLI on the fake Mac. Automated in `no-agent-cli.side`.

1. Open `/tests/harness/no-agent.html` (neither installed).
   Expected: banner `no-agent-cli` reads "Neither Claude Code nor Kiro CLI is installed. Sessions need one of them to run."
2. Click **Set up** (`no-agent-setup`).
   Expected: the banner closes and `onSetUp` ran once (`body[data-setup="1"]`); in the app it opens Settings → General.
3. Reload; click ✕ (`no-agent-dismiss`).
   Expected: the banner closes and Set up did not run.
4. Open `?claude` (only Claude Code installed).
   Expected: no banner.
5. Open `?kiro` (only Kiro CLI installed).
   Expected: no banner.
