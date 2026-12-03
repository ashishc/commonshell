# Commonshell — brand profile (2026-11-14)

The standing brief for marketing and product copy. Read it before writing anything a
user will see. What the user says in a session overrides it.

## Company
Commonshell, a desktop app for macOS with a phone web app. Made by the maker of OpenAloud.
The name is "for now" and may change, so keep it out of identifiers.

## Audience  (hypothesis, to confirm with real customers)
Software builders who use Claude Code on a Mac: developers, indie makers and founders
who ship with AI coding agents and run several sessions a week on the same projects.

## Positioning
For software builders who use Claude Code on a Mac, Commonshell is the workspace for
coding agents that remembers what worked on each project. It records what worked,
what failed and why, and gives that back to the next session, so every session starts
further along. Unlike Claude Code on its own, which starts each session from zero,
Commonshell keeps those learnings on your machine.

Open: the main alternative is assumed to be "Claude Code on its own", taken from the
site's "every new session starts from zero". Confirm, or replace with the real one
(a CLAUDE.md file, another tool).

## Value proposition
A coding agent that remembers what worked on your project.

## Tagline options
- Direct benefit: "Every session starts further along."
- Problem: "Stop re-teaching your coding agent."
- Outcome: "Build on what worked."

Open: no tagline chosen yet.

## Message pillars
1. Fewer repeated failures: what worked, what failed and why are saved with date and
   reason, and recalled for the project.
   Proof: the recall shown in-app (e.g. "recalled 3 learnings").
2. No repeat research: answers already looked up are reused instead of fetched again.
   Proof: "Zero repeat lookups in our tests, for research already on file" (site).
3. A faster start each session: project conventions come back when a session opens.
   Proof: [STAT: time to first useful change, with vs. without recall — to be measured]

Reason to believe: local-first. Learnings and files are stored on your Mac; Claude Code talks to Anthropic under your own account.

Open: following sessions from the phone is treated as a feature, not a pillar. Confirm.

## Elevator pitch
Commonshell runs Claude Code in tabs on your Mac and remembers what worked on each
project. The next session starts with the fix, not the same mistake, and answers
already found aren't looked up again. It is all stored on your machine.

## Boilerplate
Commonshell is a macOS app for software builders who use Claude Code. It records what
worked, what failed and why on each project, and gives it back to the next session,
and stores it all on your Mac. Commonshell is made by the maker of OpenAloud.

## Voice
- Direct, not blunt: say the fact first, with no hedging.
- Plain-spoken, not dumbed-down: say "learnings", not "AI memory graph".
- Factual, not hype: "Facts, not promises". No "powerful", "seamless" or "revolutionary".
- Short sentences, "you" and "we", contractions are fine, aim for about grade 8.

## Proof on file
- "Zero repeat lookups in our tests, for research already on file" (site; add test date and source).
- macOS 13+, Apple silicon and Intel.

## Standing constraints
- Don't state pricing until it is announced.
- The download is a 0.1.0 preview at https://dl.commonshell.com/mac/Commonshell_0.1.0_universal.dmg
  (R2 bucket commonshell-releases). Since 2026-11-16 it is signed with the Developer ID of
  Ashish Chaudhari (2BLRWLQHQ7) and notarized; release with scripts/release-mac.sh --upload.
- Don't use "Claude" in the product name (Anthropic's trademark).
- Users shouldn't see "commonshell" anywhere.

## Known gaps (brand audit, 2026-11-14)
- Product descriptions now use the value proposition (2026-11-14): README, About page,
  phone manifest and page description, the Mac app's bundle descriptions, and the site's
  title, description, social tags and eyebrow line. The phone and site changes are not
  live until they are deployed.
- The site's icon and colours (white arrow, neutral grey with a blue accent) don't match
  the app's mark (C>_ in saffron and gold on graphite).
- The pairing QR opens app.commonshell.com (2026-11-18). Phones paired before then still
  use pathfinder-app-g3z.pages.dev, which serves the same app. The site names the
  ~/.commonshell folder.
