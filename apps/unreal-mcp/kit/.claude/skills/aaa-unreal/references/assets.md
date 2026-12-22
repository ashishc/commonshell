# Assets, motion and sound

Licences checked 2026-12-22 from search results and model pages, not by a lawyer. Read the current licence file before you ship.

| Source | Good for | Can you sell the game? |
|---|---|---|
| Script in Blender (`blender` tools) | Props, modular kits, LODs | Yes, it's yours |
| Fab, Quaternius, Kenney and similar | Filling a world | Read each item's licence |
| TRELLIS.2 (picture to 3D) | Drafts, background props | Model is MIT, but its usual pipeline includes RMBG-2.0 (non-commercial) and NVIDIA libraries with their own terms: replace or check them |
| Hunyuan3D 2.1 | Drafts | Limited: not licensed in the EU, UK or South Korea |
| HY-Motion 1.0 (text to motion) | Draft motion | Free below 100 million monthly users; reported to have the same region limits |
| NVIDIA Kimodo | Draft motion | Code is Apache-2.0; each model file has its own licence |
| Stable Audio Open | Sound effects | Yes below $1 million yearly revenue |
| Sony Woosh | | No, non-commercial |

## From generated to usable

1. Generate several, pick one, treat it as a sculpt.
2. In Blender: real size, clean topology, UVs, one or two materials, LODs, collision. Skip this and it shows.
3. Check the exported file: triangles, materials, size in cm.
4. Import, look at it in the game's light beside approved assets.
5. Add the line to `assets/manifest.json`, with `ai_generated`.

Don't prompt with a living artist's name, another game or a real person's face.

## Stores

- **Steam** asks you to declare AI-made content that players see or hear. Coding help doesn't count ([January 2026 change](https://www.pcgamer.com/software/ai/steam-updates-ai-disclosure-form-to-specify-that-its-focused-on-ai-generated-content-that-is-consumed-by-players-not-efficiency-tools-used-behind-the-scenes/)). The manifest is your answer.
- **Google Play, App Store**: not checked. Read their rules before submitting.
- **Unreal** costs 5% of what a game earns above its first $1 million ([licence](https://www.unrealengine.com/eula/unrealengine)). The licence changed on 10 December 2026: read it before accepting.
