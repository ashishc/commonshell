# Unreal connector: spec

**Problem.** An agent can write Unreal code but can't see the result: it can't look at the level, place an actor, press Play, read the log or take a picture. So it can't iterate.

**What it is.** `commonshell-unreal-mcp`, an MCP server like `apps/browser-mcp`, plus a small Python-only Unreal plugin it installs into the project. No C++, so no Xcode or compile step.

```
agent ──stdio MCP──> server.mjs ──HTTP, 127.0.0.1 + token──> CommonshellUnreal plugin (editor's Python, game thread)
  │                      └─ reads Saved/Logs and screenshots from disk; runs .side files (side.mjs)
  └─ Commonshell memory (memory_search / memory_record), as in every session
```

## It must

| # | Requirement |
|---|---|
| U1 | Say what is missing when it can't connect: no project, plugin not installed, editor not running. |
| U2 | Install the plugin into a project without touching anything else in it. |
| U3 | List actors and assets, and read an actor's properties. |
| U4 | Create, change and delete actors, each as one undo step in the editor. |
| U5 | Create a material (color, metallic, roughness, glow) and a Blueprint class with a parent and defaults. Never overwrite an asset. |
| U6 | Start and stop Play In Editor, and read actors in the running game. |
| U7 | Take a screenshot, read the log (errors only if asked), run Unreal automation tests. |
| U8 | Run `.side` files against the game, from a tool or the command line, and always stop the play session it started. |
| U9 | Tell the agent to search memory before work and record what it learned; a failed `.side` run carries the facts to record. |

## It must not

- Listen beyond this computer, or answer a request without the token (`Saved/Commonshell/bridge.json`, mode 0600, new on each editor start).
- Open another level over unsaved changes unless told to.
- Copy Epic's own MCP server. From UE 5.8 Epic ships one (experimental) with far more editor tools. Use both: Epic's for breadth, this one for `.side` tests, memory and UE versions before 5.8.

## Why not the Remote Control API

It is the documented HTTP route, but UE 5.5 changed the object path of Python-defined classes, which broke connectors built on it, and it has no token for local callers.

## `.side` for Unreal

Same JSON as every Commonshell test. `url` is `unreal://<Project>`.

| Command | Target | Value |
|---|---|---|
| `open` | level, `/Game/Maps/Arena` | |
| `play`, `stop` | | |
| `console` | console command | |
| `pause` | ms | |
| `waitForElementPresent`, `waitForElementNotPresent` | `actor=Door` | timeout ms (default 15000) |
| `assertElementPresent`, `assertElementNotPresent` | `actor=Door` | |
| `assertText`, `waitForText` | `actor=Door@bIsOpen` | expected text (`waitForText`: waits 15 s) |
| `assertLogPresent`, `assertLogNotPresent` | text in the log since the test started | |
| `captureScreenshot` | file name | |

## Later (not in this change)

`cs test --target unreal`; player input in `.side` (today: `console`); Blueprint graph editing (use Epic's tools); a run on a real editor in CI.
