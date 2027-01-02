# Unreal connector: smoke test on a real editor

Needs Unreal Engine 5.4+ and a project from the Blank template, with the plugin installed (`node apps/unreal-mcp/server.mjs --install <Project>.uproject`) and the editor open.
Automated version of steps 4 to 7: `smoke.side`. **Not yet run on a real editor**; `server.test.mjs` runs it against `fake_editor.py`.

| # | Steps | Expected |
|---|---|---|
| 1 | Call `unreal_status`. | `connected: true`, with the engine version and the open level. |
| 2 | Call `unreal_create_material` with path `/Game/M_Glow`, then `unreal_spawn` with what `/Engine/BasicShapes/Cube`, label `Beacon`, material `/Game/M_Glow`. | A cube called Beacon in the level. Edit > Undo removes it. |
| 3 | Call `unreal_level` with action `save`. | The level is saved. |
| 4 | Call `unreal_play` with action `start`. | The game runs in the editor. |
| 5 | Call `unreal_actor` with label `Beacon`. | Its location, from the running game (`world: game`). |
| 6 | Call `unreal_screenshot`. | A picture with the cube in it. |
| 7 | Call `unreal_play` with action `stop`. | The editor is back to editing. |
