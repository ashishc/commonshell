# Commonshell Unreal MCP

Lets an AI agent work on the Unreal project open on this computer: look at the level, add and change actors, make materials and Blueprint classes, press Play, take screenshots, read the log, and run `.side` tests. What it must do is in [SPEC.md](SPEC.md).

**Status: MVP, not yet run on a real Unreal editor.** The tests run the real server and plugin code against a stand-in editor (`tests/fake_editor.py`), and the Unreal calls were checked by name and signature against Python stubs of UE 5.6. First thing to do on a computer with Unreal: [tests/smoke.md](tests/smoke.md).

## Set up

Needs Node 22+ and Unreal Engine 5.4+. It isn't on npm yet; run it from this repo.

1. Add the plugin to the project, then open (or restart) the project in Unreal:

   ```sh
   node apps/unreal-mcp/server.mjs --install ~/Games/Demo/Demo.uproject
   ```

2. Add the server to the agent. Claude Code:

   ```sh
   claude mcp add commonshell-unreal -- node "$PWD/apps/unreal-mcp/server.mjs" --project ~/Games/Demo/Demo.uproject
   ```

3. Ask the agent to call `unreal_status`.

If Unreal is slow to answer while it is in the background, turn off Editor Preferences > General > Performance > Use Less CPU when in Background.

## Tools

| Tool | What it does |
|---|---|
| `unreal_status`, `unreal_install` | Connect, or say what is missing. |
| `unreal_assets`, `unreal_actors`, `unreal_actor` | Look at the project, the level or the running game. |
| `unreal_spawn`, `unreal_set_actor`, `unreal_delete_actor` | Change the level; one undo step each. |
| `unreal_create_material`, `unreal_create_blueprint` | New assets; never overwrites. |
| `unreal_level` | Save, open or make a level. |
| `unreal_play`, `unreal_console`, `unreal_screenshot`, `unreal_logs` | Play the game and see what happened. |
| `unreal_run_tests`, `unreal_run_side` | Unreal automation tests; Commonshell `.side` tests. |
| `unreal_python` | Python in the editor, for the rest. |

`.side` files also run from the command line (exit code 1 when a test fails):

```sh
node apps/unreal-mcp/server.mjs --project ~/Games/Demo --side apps/unreal-mcp/tests/smoke.side
```

## With Epic's MCP server (Unreal 5.8+)

Epic's [Unreal MCP plugin](https://dev.epicgames.com/documentation/en-us/unreal-engine/unreal-mcp-in-unreal-editor) is experimental and has many more editor tools. Turn on the plugins Unreal MCP and All Toolsets, then:

```sh
claude mcp add --transport http unreal-mcp http://127.0.0.1:8000/mcp
```

The two run side by side.

## Starting a game

[`kit/`](kit/README.md) is a starting folder: agent roles, a skill for high-end Unreal work, test patterns, and scripts for Blender and test phones.

## Security

The plugin listens on 127.0.0.1 only and answers only requests with the token in `Saved/Commonshell/bridge.json` (readable by you alone; new on each editor start). Whoever has the token can run Python in the editor, so as your user: don't share that file, and keep `Saved/` out of git, as Unreal's usual `.gitignore` does. Epic's server has no token.

## Tests

`npm test` in this folder (needs `python3`).
