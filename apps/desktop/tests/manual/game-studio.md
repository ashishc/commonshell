# Game Studio (design A, "Preview first")

Visual spec: `docs/mockups/studio.html` in the game-studio repo, option A, picked
2026-12-14. This first version covers what works without Unreal installed:
games, the settings form, the agent's marked changes, undo and `gs check`.
The live view, builds and playtests say what they need instead of showing fakes.

Setup for every case: the test bridge (`scripts/test-studio-ui.sh`) with
`CS_STUDIO_ROOT` set to an empty temp folder and `GS_BIN` set to game-studio's `gs`.

## Spec

- S1 Studio opens from the desktop's Tools menu.
- S2 With no games, it opens on Your games; a game started from a template opens in Workspace.
- S3 Workspace shows the game view's state honestly (no Unreal yet, and that you can keep working), the ask box, and the settings form with the game's values.
- S4 Changing a setting saves it to game.toml, keeps the file's comments, and shows as your change.
- S5 A change made to game.toml by someone else (the agent) is marked "was …", counted in the Settings header, and listed as the agent's; Clear the marks removes them.
- S6 Undo on a change puts the old value back.
- S7 The check chip shows `gs check`'s result.

## STUDIO-1 Open the Studio with no games (S1, S2)

1. Open the app, click Tools, click Game Studio. → The Studio opens on "Your games", with "No games yet" and three starting points.

## STUDIO-2 Start a game from a template (S2, S3, S7)

1. Type "Steel Yard" in the name box, Arena shooter is picked, click Start. → Workspace opens, titled "Steel Yard", with "Game file OK".
2. Look at the game view. → "You can keep making your game", with what Unreal is for and how to set it up.
3. Open Enemies in Settings. → Number of enemies 6, Run speed 3.

## STUDIO-3 Change a setting by hand (S4)

1. Set Number of enemies to 9 and leave the field. → The field shows 9; Latest changes lists "Enemies · number of enemies 6 → 9", by You.
2. Read game.toml. → `count = 9`, and the template's comments are still there.

## STUDIO-4 The agent's change is marked (S5, S6)

1. Outside the app, change `speed = 3.0` under [enemies] to `speed = 5.0`. → Within a few seconds, Run speed shows "was 3", the header says "1 changed by the agent", and the change is listed as The agent's.
2. Click Clear the marks. → The "was 3" mark and the header count go away.
3. Click undo on the agent's change. → Run speed is back to 3 and game.toml has `speed = 3.0`.
