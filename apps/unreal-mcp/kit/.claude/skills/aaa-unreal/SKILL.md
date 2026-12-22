---
name: aaa-unreal
description: How to make a high-end Unreal game with agents - which engine features to use on which device, the asset, animation and audio pipeline, frame budgets, testing, and packaging for phones. Use for any planning, asset, level, performance, playtest or build work in an Unreal project.
---

# High-end Unreal games with agents

"AAA quality" here means one small game polished to that level, not a big one. Agents make code, layouts, tests and variations cheap. They don't make taste cheap, so spend the person's time there.

## Order of work

1. **Prototype** in grey boxes. Ask one question: is it fun? Stop here if not.
2. **Vertical slice**: one room at final quality on the weakest target device. This sets the real cost of everything else.
3. **Production**: repeat the slice. Agents do variations, tests, dressing and tuning.
4. **Polish**: only what players noticed.

## Pick the tool

| Need | Use |
|---|---|
| Change the open project (Blueprint graphs, Niagara, Sequencer, PCG, profiling) | Epic's `unreal-mcp` (UE 5.8+, experimental) |
| `.side` tests, memory, UE 5.4 to 5.7 | `commonshell-unreal` |
| Make or fix a mesh, UVs, LODs, export | `blender` |
| Phone life cycle | `scripts/phone.sh` |
| Large procedural systems | PCG first; Houdini only if you have a licence |

Call `unreal_status` first. If the editor isn't running, write code and tests, and say what is unverified.

## Read when needed

- `references/pipeline.md`: features per platform, world, characters, tests, packaging commands
- `references/budgets.md`: frame, triangle and memory limits, and how to measure
- `references/assets.md`: generating art, motion and sound, and which licences allow sale

## Traps

- Nanite and Lumen are desktop and console features. A game for phones needs its own meshes, LODs and lighting from day one.
- An agent's screenshot check catches "missing" and "broken", not "ugly".
- The editor's frame rate means little. Measure a packaged build on the device.
- Epic's MCP docs say it has no login: any program on the computer can use it while the editor runs.
