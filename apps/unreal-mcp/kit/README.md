# Game kit

A starting folder for making an Unreal game with agents: eight roles, one skill, a memory layout, test patterns and tool settings.

**Status:** the Blender and phone scripts have been run on a Mac. Nothing here has run on a real Unreal editor yet.

```sh
cp -R apps/unreal-mcp/kit ~/Games/MyGame      # or copy it into an existing project
export COMMONSHELL_REPO="$PWD" UNREAL_PROJECT=~/Games/MyGame/MyGame.uproject
```

Open the folder in Commonshell, fill in `design/pillars.md`, and ask the producer to plan the first prototype.

| Path | What it is |
|---|---|
| `CLAUDE.md` | How work runs, where memory goes, what needs a person |
| `.claude/agents/` | producer, gameplay-engineer, level-designer, technical-artist, audio-designer, performance-engineer, qa-playtester, build-engineer |
| `.claude/skills/aaa-unreal/` | Features per platform, budgets, asset licences, packaging |
| `.mcp.json` | Epic's Unreal MCP, ours, and Blender's |
| `scripts/blender-mcp.sh` | Blender for agents, on localhost with no internet |
| `scripts/phone.sh` | A `.side` file on the one phone you name |
| `tests/commonshell/` | A level test and a phone test to copy |

## Blender

Uses [Blender Lab's own MCP server](https://projects.blender.org/lab/blender_mcp) 1.0.3 (needs Blender 5.1+, `uv` and git):

```sh
T=~/.commonshell/gamedev/tools; mkdir -p "$T"
git clone --depth 1 -b v1.0.3 https://projects.blender.org/lab/blender_mcp.git "$T/blender-mcp-1.0.3"
uv venv -p 3.12 "$T/blender-mcp-venv"
uv pip install -p "$T/blender-mcp-venv/bin/python" "$T/blender-mcp-1.0.3/mcp"
blender --command extension build --source-dir "$T/blender-mcp-1.0.3/addon/blender_mcp_addon" --output-dir "$T"
scripts/blender-mcp.sh bridge      # leave it running
```

Any program on the computer can send the bridge Python while it runs, so stop it when you're done.
