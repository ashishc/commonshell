# Commonshell market research (November 2026)

Assuming the audience in brand.md (software builders who use Claude Code on a Mac) and the goal of
finding the position Commonshell can own, and the opening to go after first. Adjust if wrong.

Sources are listed at the end. Many are third-party blogs or vendor comparison posts; numbers marked
"secondary" weren't checked against the original survey or announcement.

## 1. The market in five facts

1. **Claude Code is a large, fast-growing market.** Anthropic said in February 2026 that Claude Code's
   run-rate revenue had passed $2.5B and more than doubled since January, with weekly active users
   doubling and business subscriptions quadrupling. Enterprise is more than half of that revenue.
2. **Developer adoption jumped in a year (secondary).** A JetBrains survey from January 2026 is cited as
   18% of developers using Claude Code at work (24% in the US and Canada), up from about 3% in mid-2025.
   A Pragmatic Engineer survey of 906 developers (February 2026) is cited as Claude Code at 46% "most loved".
3. **Anthropic is filling the gaps itself.** In 2026 it shipped auto memory (Claude writes MEMORY.md per
   project, on by default), Remote Control (continue a running session from the Claude app, February),
   Dispatch (start new tasks on your desktop from your phone, March, research preview), and a redesign of
   the Claude Code desktop app for parallel agents (April 14).
4. **The leading third-party Mac workspace was just bought.** Meta acquired Conductor on November 4, 2026.
   Conductor Cloud shuts down this month (reported as November 20), and the desktop app gets updates only
   until early 2027. Conductor raised a $22M Series A in March 2026.
5. **The rest of the category is churning.** Crystal was deprecated in February 2026 in favour of a paid
   closed-source successor (Nimbalyst); the company behind Vibe Kanban shut down in April 2026 (the
   project lives on as community open source); Sculptor (Imbue) is still an early research preview.

## 2. Jobs to be done

| Job | What the builder wants | Who does it today |
|---|---|---|
| Functional: run several agents | Work on more than one task or repo at once without losing track | Conductor, Claude Code desktop, Omnara, terminal tabs |
| Functional: stop repeating mistakes | The agent remembers what worked, what failed and why, per project | CLAUDE.md, auto memory, claude-mem, Basic Memory, mem0 |
| Functional: keep going away from the desk | Check on, answer and start sessions from a phone | Remote Control, Dispatch, Happy, Omnara |
| Emotional | Feel in control of agents, and trust they won't redo the same dumb mistake | Nobody claims this directly |
| Social | Ship like a bigger team as a solo builder or small team | Implied by everyone, owned by no one |

## 3. Competitors

### First party (the biggest threat: free and built in)

| | What it does | Gap Commonshell can use |
|---|---|---|
| Claude Code desktop (redesign, Apr 2026) | Parallel agents in Anthropic's own app | Claude only; memory is the basic auto memory |
| Auto memory + CLAUDE.md | Claude writes notes per project; MEMORY.md index loaded up to its first 200 lines | No proof the notes help, no trust levels, no reuse of research, no team sharing |
| Remote Control (Feb 2026) | Continue a running local session from the Claude app | Reportedly can't start new sessions from mobile |
| Dispatch (Mar 2026) | Send a new task from the phone to your desktop | Research preview; early reviews call it not yet very useful |

### Multi-agent workspaces (direct)

| | Positioning | Status | Price (unverified) |
|---|---|---|---|
| Conductor | Run 5–10 Claude Code / Codex agents in parallel on your Mac, each in its own git worktree | Bought by Meta Nov 4, 2026; Cloud closing; desktop updates until early 2027 | Free tier; Pro reported at $10–50/month |
| Nimbalyst | Paid, closed-source successor to Crystal | Active | Paid |
| Sculptor (Imbue) | Agents in containers, desktop app | Early research preview | n/a |
| Vibe Kanban | Kanban board that runs an agent per card | Company shut down Apr 2026; community-maintained | Free (open source) |

### Phone control (direct on one job)

| | Positioning | Notes |
|---|---|---|
| Happy | Open-source client to control Claude Code, Codex and Gemini CLI from iOS, Android or web, end-to-end encrypted | Free; npm install, run `happy` instead of `claude` |
| Omnara | "Command center for coding agents": phone, desktop app, cloud sandboxes, Apple Watch, parallel worktrees | Moving closest to an all-in-one; price unclear |

### Memory layers (indirect)

| | Positioning | Notes |
|---|---|---|
| claude-mem | Plugin that captures session observations and injects relevant context later | Open source; reported at ~84k GitHub stars (secondary) |
| Basic Memory | MCP server over plain Markdown, works with Claude Code and Codex | AGPL |
| mem0 | General memory layer for agents | OpenMemory reportedly being sunset (unconfirmed) |
| ByteRover | Memory across projects and teams, local context tree with optional cloud sync | Team angle overlaps with Commonshell's teams |
| agentmemory | Open-source memory layer with self-reported LongMemEval scores | Benchmarks are self-reported |

### Substitutes

CLAUDE.md files plus auto memory, terminal tabs or tmux, and doing nothing. For most Claude Code users today,
"good enough" is Anthropic's built-in features. That is the real default to beat.

## 4. Gap analysis

- **No one combines all three jobs around proven memory.** Omnara is closest on control surfaces (phone,
  desktop, worktrees) but doesn't lead with learning. Memory tools don't run or watch sessions. Anthropic
  covers each job separately, at a basic level.
- **"Memory" alone is commoditised.** Auto memory is on by default and claude-mem is free and popular. A
  claim like "Commonshell remembers" loses to "Claude already remembers". The defensible claim is memory
  that's *checked*: trust levels from graded outcomes, research reused only when proven, and learnings
  shared with a team peer to peer.
- **Phone control alone isn't a business.** Happy is free and open source, and Remote Control is built in.
  The phone app is a reason to choose Commonshell, not the thing to sell.
- **Feature gap vs. the leaders: no worktree isolation.** Conductor and Omnara give each agent its own git
  worktree. Commonshell runs each tab in a folder, with no worktree isolation. Parallel agents on one repo
  is a core expectation in this category.
- **A timing gap: Conductor's users need a new home.** They are Mac users running parallel Claude Code
  agents, which is Commonshell's exact audience, and their tool stops updating in early 2027.

## 5. Positioning

Two axes customers choose on: **how much the agent learns** (none → notes → checked, proven learnings) and
**where you can control it** (one desktop app → desktop plus phone → plus cloud).

- Crowded: "desktop app, notes-level memory" (Claude Code desktop, Conductor, Nimbalyst) and "memory
  plugin, no control surface" (claude-mem, Basic Memory, mem0).
- Open: **checked learnings + desktop + phone, all local**. Nobody claims it.

Recommended position (consistent with brand.md): *For software builders who use Claude Code on a Mac,
Commonshell is the workspace where your agents learn what works on each project, and can prove it. Unlike
Claude Code's built-in memory, every learning is graded by what happened next, research isn't looked up
twice, and it all stays on your Mac — with your phone as a second screen.*

## 6. Recommendations (therefore we should...)

1. **Run a Conductor migration push now.** A "Moving from Conductor?" page and a short guide, in the
   channels Conductor users read (Hacker News, r/ClaudeAI, awesome-claude-code lists, X). Its desktop
   app stops updating in early 2027, so the window is now through early 2027.
2. **Close the worktree gap.** Optional git-worktree isolation per session, so parallel agents on one repo
   don't collide. Without it, Conductor users won't switch.
3. **Sell checked learning, with proof against the default.** Publish a head-to-head: the same tasks with
   Claude Code auto memory vs. Commonshell, measuring repeated failures and repeated lookups. The site's
   "zero repeat lookups in our tests" claim needs this comparison behind it.
4. **Price around teams, keep the core free (hypothesis).** Competitors cluster at a free tier plus roughly
   $10–50/month. A free local app with paid team learning (the P2P team memory) fits Commonshell's
   strength. Test before committing.
5. **Make the phone a supporting pillar, not the headline.** It's a strong demo ("answer your agent from
   the train"), but Happy is free and Remote Control is built in.
6. **Fix the trust basics before the push.** Sign and notarize the installer (in progress), connect
   commonshell.com, and remove "commonshell" from what users see.

## 7. To validate (not yet evidence)

- Interview 5–10 Conductor users: what made them choose it, what they'd lose, what would make them switch.
- Measure repeat failures and repeat lookups with and without Commonshell's learnings, on real projects.
- Check how much auto memory already satisfies builders before leading with memory in ads.
- Confirm competitor pricing on their own pages; the numbers above are from aggregators and conflict.

## Sources

- Meta acquires Conductor: [Axios](https://axios.com/2026/11/04/meta-acquires-ai-coding-startup-conductor), [SiliconANGLE](https://siliconangle.com/2026/11/04/meta-acquires-ai-coding-startup-conductor-whose-app-runs-several-coding-agents-at-once/), [InfoWorld](https://www.infoworld.com/article/4245065/meta-acquires-conductor-as-ai-coding-shifts-toward-multi-agent-development.html), [The Next Web](https://thenextweb.com/news/meta-acquires-conductor-ai-coding-agents-superintelligence-labs), [Let's Data Science](https://letsdatascience.com/news/meta-acquires-conductor-ending-sign-ups-and-shutting-conduct-b7a47664), [Tech Insider](https://tech-insider.org/meta-acquires-conductor-ai-coding-startup-nov-20-shutdown-2026/)
- Conductor: [Series A](https://www.conductor.build/blog/series-a), [pricing](https://conductor.build/pricing), [Hashnode alternatives](https://hashnode.com/blog/conductor-alternatives), [vibecoding.app review](https://vibecoding.app/blog/conductor-review), [Morph overview](https://www.morphllm.com/conductor-ai-coding)
- Category round-ups: [agentsroom: best multi-agent tools](https://agentsroom.dev/blog/best-multi-agent-coding-tools), [Nimbalyst: best multi-agent tools](https://nimbalyst-website.pages.dev/blog/best-multi-agent-coding-tools-2026/), [CodeAgentSwarm guide](https://www.codeagentswarm.com/en/guides/best-tools-to-run-multiple-ai-coding-agents)
- Anthropic: [Claude Code desktop redesign](https://claude.com/blog/claude-code-desktop-redesign), [Claude Code on mobile docs](https://code.claude.com/docs/en/mobile), [TechRadar on Remote Control](https://www.techradar.com/pro/anthropic-reveals-remote-control-a-mobile-version-of-claude-code-to-keep-you-productive-on-the-move), [Dispatch and Remote Control explained](https://radar.firstaimovers.com/claude-code-remote-control-dispatch-multi-device-guide-2026-v2)
- Auto memory: [Claude Code memory explained](https://blog.memoryplugin.com/claude-code-memory/), [auto memory guide](https://claudefa.st/blog/guide/mechanics/auto-memory)
- Phone control: [Omnara on the App Store](https://apps.apple.com/app/id6748426727), [Omnara vs Happy vs SeaWork](https://seawork.ai/en/blogs/omnara-vs-happy-vs-seawork/), [Happy overview](https://korben.info/en/happy-claude-code-mobile-assistant.html), [best mobile control apps](https://codeongrass.com/blog/best-app-to-control-coding-agents-from-mobile/)
- Memory layers: [claude-mem v13](https://www.augmentcode.com/learn/claude-mem-v13-persistent-agent-memory), [agentsroom: memory solutions](https://agentsroom.dev/blog/ai-agent-memory-solutions), [mem0 on coding agents](https://mem0.ai/blog/ai-powered-coding-agents-that-actually-remember-your-codebase), [agentmemory review](https://dev.to/andrew-ooo/agentmemory-review-persistent-memory-for-ai-coding-agents-55g2)
- Market size: [Bloomberg](https://www.bloomberg.com/news/articles/2026-02-20/the-surprise-hit-that-made-anthropic-into-an-ai-juggernaut-mlve4nc2), [Claude Code $2.5B run rate](https://news.lavx.hu/article/anthropic-s-claude-code-hits-2-5b-run-rate-revenue-doubling-in-six-weeks), [Claude Code statistics (secondary)](https://www.gradually.ai/en/claude-code-statistics/)
