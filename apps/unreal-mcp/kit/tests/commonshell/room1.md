# Room 1: the bridge

A pattern to copy, for the planned game Last Light: it needs that game's `Bridge1`, `bSolid` and `MoveLamp <lamp> <x> <y> <z>`, which don't exist yet. `kit.test.mjs` runs it against a small stand-in with the same rule.

Rule: a thing is solid when a lamp is in range and nothing blocks the line between them.

| # | Steps | Expected |
|---|---|---|
| 1 | Open Room1 and play. | Bridge1 is there and not solid. |
| 2 | Move lamp 1 next to the bridge. | Bridge1 becomes solid; screenshot. |
| 3 | Move the lamp far away. | Bridge1 stops being solid. |
| 4 | New run: put the lamp in range, behind the wall. | Bridge1 stays not solid; no errors in the game's log. |

A person checks: is it clear that light made the bridge solid, and is that fun?
