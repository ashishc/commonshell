# Codex tabs

Spec (PR: Codex as a Commonshell engine):

- S1 The New menu offers Codex when `codex` is installed.
- S2 In chat mode a Codex tab runs the person's own Codex (`codex app-server`
  through `cs codex-acp`) and answers.
- S3 Codex's command and file approvals show as permission cards; allowing one
  lets Codex go on, and the chat shows the call and its result.
- S4 In terminal mode a Codex tab runs Codex's own UI.

Run: `scripts/test-codex-ui.sh` (real Codex, uses a little quota; CODEX_MODEL picks
a model that works for the account).

## CODEX-1 Codex chat tab answers (S1, S2)

1. Open the app (chat mode, trusted work folder). Expected: the New-agent menu button is shown.
2. Open the New-agent menu. Expected: a Codex entry (`engine-codex`) is listed.
3. Pick Codex. Expected: a Codex tab opens with a chat input.
4. Send "Reply with just the word PONG." Expected: a reply containing PONG.

## CODEX-2 Approvals become permission cards (S3)

1. In the Codex tab, send "Run the shell command `touch made-by-codex` and say done."
   Expected: a permission card for the command comes up.
2. Allow it. Expected: the card shows it was allowed, and a reply saying done follows.

## CODEX-3 Codex terminal tab (S4)

1. Switch Settings → Mode to Terminal. Expected: the switch finishes.
2. Open the Codex tab. Expected: a terminal shows Codex's UI (its banner, "OpenAI Codex").

## Step checks (2026-12-16, Codex 0.178.0, CODEX_MODEL=global.openai.gpt-6.2-sol)

| Case | Result | Seen |
| --- | --- | --- |
| CODEX-1 | pass | `engine-codex` listed; tab opened with a chat input; reply "PONG". |
| CODEX-2 | pass | Card named `touch made-by-codex`; after Allow it reads "Allowed: run a command"; reply "done"; the file exists in the work folder. |
| CODEX-3 | pass | After the switch the tab shows a terminal with Codex's "OpenAI Codex" banner and no restart button. |
