# Budgets

Only rows marked Epic are published numbers. The rest are our starting points: replace them with measurements from your vertical slice.

| | PC, console 60 fps | Phone 30 fps | From |
|---|---|---|---|
| Frame | 16.7 ms | 33.3 ms | arithmetic |
| Aim for | 14 ms | 22 ms, so it doesn't overheat | ours |
| Global illumination and reflections | Lumen at Epic quality: about 8 ms at 1080p on consoles; High quality is the one meant for 60 fps | baked | Epic |
| Draw calls in view | 2,000 to 3,000 | 700 or fewer | ours; Epic |
| Triangles in view | Nanite, so watch materials and overdraw instead | 500,000 or fewer | ours; Epic |
| Texture samplers per material | 16 | 5 | ours; Epic |
| Hitches over 50 ms | none in 10 minutes | none in 10 minutes | ours |
| Heat | | same frame rate after 15 minutes | ours |

Epic's phone numbers come from a guide written for old devices (iPad 4), so they are safe rather than tight. [Phones](https://dev.epicgames.com/documentation/en-us/unreal-engine/performance-guidelines-for-mobile-devices-in-unreal-engine), [Lumen](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine).

## Measure

1. Packaged build, target device, fixed camera path, 3 runs.
2. `stat unit`: the largest of Game, Draw and GPU is the limit. Fix only that one.
3. `stat gpu` or Unreal Insights for the item; `stat streaming` and `memreport -full` for memory.
4. Record before and after with the device and engine version.

Usual first fixes: too many moving shadow lights, see-through layers, unique materials, Tick, textures larger than they look on screen.
