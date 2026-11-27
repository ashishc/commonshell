# Commonshell market analysis and growth plan (19 November 2026)

Assuming the goal is to make Commonshell the app people use to **build something and then market
it**, starting from today's product (Mac app + phone, Claude Code and other agents in tabs, learnings,
Projects, Schedule, Microbrowser, teams). This updates `market-research-2026-11.md` (15 Nov). Personas and
segment sizes are **hypotheses** until we have customer interviews. Numbers marked *(secondary)* come
from blogs or aggregators and weren't checked against the original.

## 1. Bottom line

1. **"Build and market" is now a real category, and Lovable got there first.** In October 2026 Lovable
   added growth tools: set a goal ("first 100 signups"), and it plans SEO work and runs Google and Meta ad
   campaigns from the same chat that built the app. Replit has an SEO agent. Competing head-on with
   browser app builders for *non-coders* is a fight with $10B+ companies on their home ground.
2. **The opening is the builder who has outgrown the browser builder.** Solo founders are now most new
   startups (63% of Stripe Atlas C-corps in Q2 2026, a record), and 39% of professional developers use
   Claude Code at work *(secondary, JetBrains)*. These people own their code, run agents on their own
   machine, and still have to do their own marketing. Nobody gives them one place for building and
   growing that runs locally, works with any agent, and remembers what worked.
3. **The Conductor window is mostly gone.** Orca (free, MIT, migration guide) became the default
   replacement within two weeks; Paradev, T3 Code and Emdash split the rest. Commonshell isn't on any
   "Conductor alternatives" list. A migration page is still cheap, but it won't drive growth by itself.
4. **We can't measure growth yet.** commonshell.com has no analytics, so site visits, downloads and
   installs are invisible. The app's usage events in the last 30 days (about 31 app opens, 52 sessions)
   look like our own use. Fix this before spending on anything else.
5. **Recommended wedge: "the Mac workspace where your agents build *and* launch your product, and
   remember what worked."** Learnings fit marketing even better than code: which headline converted,
   which channel flopped, and why. Prove it by marketing Commonshell *with* Commonshell, in public.

## 2. What changed since 15 November

| Change | Why it matters |
|---|---|
| Lovable growth tools (mid-Oct 2026): goal-based plans, Google/Meta ads, SEO and AI-search review with Semrush data, no fee on ad spend; on Free, Pro and Business plans | The "build then grow" job is validated, and the leader of the no-code segment now owns it |
| Replit SEO Agent grades every deploy *(secondary)* | App builders are adding marketing one feature at a time |
| Orca: free, MIT-licensed, any CLI agent in its own worktree, "Migrate from Conductor" guide; star counts reported anywhere from 4.7k to 111k *(secondary)* | The agent-workspace category is going free and open source. A paid "workspace" alone won't sell |
| Paradev (was Superset): worktree per agent; Team plan reported at $60 per user per month *(secondary)* | There is a paid team tier in this category, priced per seat |
| Anthropic: unified Claude app (chat and Cowork together, 10 Nov), Remote Control replies stream to the phone, Code Mode for agent teams | Anthropic keeps closing basic gaps (phone follow-along, parallel agents). Don't compete on those |
| Cowork marketing bundle (May 2026): brand voice docs, content repurposing, campaign briefs *(secondary)* | Marketers already run Claude agents over folders of files. That is Commonshell's model too |
| Omnara pivoted (Jan 2026) from a phone command center to an open-source agent platform *(secondary)* | One fewer direct phone-control competitor |
| AI marketing agents for founders: Numa (desktop app that posts from the founder's accounts), HeyCatch ("first 100 paying users without ads"), BlogBurst ($19.90 per month) | Founders will pay for marketing help, but these tools don't build anything and don't learn from results |

## 3. Who builds now

| Signal | Number | Confidence |
|---|---|---|
| Solo founders' share of Stripe Atlas C-corps, Q2 2026 | 63%, an all-time high | Primary (Stripe) |
| Top-decile solo-founded Atlas startups, 6-month revenue | +19% year on year (median −23%) | Primary (Stripe) |
| Professional developers using Claude Code at work | 39% (May–July 2026), up from 18% in January | Secondary (JetBrains survey, cited) |
| People who built software with AI tools and have no formal programming background | 34% (Zapier, about 800 US employees); 63% of "vibe coding" users in a widely repeated figure | Zapier: primary survey; 63%: unverified |
| AI app builder market, 2026 | about $4.7B | Secondary, unverified |
| Lovable revenue | estimates from $300M to $500M ARR | Secondary, conflicting |

What this says: the person shipping a product is more and more often **one person** doing the
building *and* the selling. The top performers pull away from the median, which suggests leverage, not
just access to tools, decides who wins.

## 4. Segments

Scored 1–5 on size, fit with what Commonshell does today, how easy they are to reach, and value.

| Segment | Size | Fit | Reach | Value | Notes |
|---|---|---|---|---|---|
| **A. Solo technical founders** who build with Claude Code (or Codex, Kiro) on a Mac and must market what they ship | 4 | 5 | 4 | 4 | **Beachhead.** Uses every Commonshell feature: tabs, learnings, Projects, Schedule, Microbrowser, phone |
| B. Developers running parallel agents (ex-Conductor, Orca users) | 3 | 4 | 4 | 3 | Strong fit, but free tools cover the basic job; lead with learnings |
| C. Small product teams (2–10) sharing what works | 3 | 4 | 3 | 5 | Paid tier later (P2P team learnings); needs proof from A first |
| D. Non-coding builders ("vibe coders") | 5 | 2 | 3 | 3 | Lovable and Replit own this. Revisit once Commonshell can start from an idea without a terminal |
| E. Marketers using Claude Code or Cowork for content and reports | 4 | 3 | 3 | 3 | Second wedge: same workspace, marketing projects instead of code |

## 5. Beachhead persona: the solo technical founder (hypothesis)

- **Who:** an indie maker or first-time founder, often ex-engineer, building a SaaS or app alone or with
  one partner. Pays for Claude Max or Pro. Ships on a Mac, checks in from a phone.
- **Goals:** ship the product, get the first 100 users, then the first $1k MRR, without hiring.
- **Pains:** agents repeat the same mistakes; context is lost between sessions; marketing is a second
  job with no system (posts, landing page, SEO, launch day); can't tell which marketing worked; juggling
  many tools (Claude Code, Conductor or Orca, Notion, Buffer, analytics).
- **Objections:** "Claude Code already does this", "another app to learn", "is my code and data safe",
  "will this be around next year" (they just watched Conductor get bought).
- **Triggers:** a launch coming up; a failed launch; their tool shutting down (Conductor); hitting a
  limit in Lovable and moving to code they own; a teammate joining.
- **Where they are:** X (build in public), Hacker News, Indie Hackers, r/SideProject, r/ClaudeAI,
  r/ClaudeCode, Product Hunt, YouTube tutorials, awesome-claude-code lists, newsletters (TLDR, daily.dev).

## 6. Jobs to be done, build to growth

| Stage | Job | Today they use | Commonshell today | Missing |
|---|---|---|---|---|
| Build | Run agents on the code, in parallel, without collisions | Claude Code, Orca, Paradev | Tabs, worktree per session, any agent (Claude, Kiro, ACP) | — |
| Build | Stop repeating mistakes | CLAUDE.md, auto memory, claude-mem | Graded learnings, research reuse | Proof against auto memory (planned eval) |
| Test | See the app work | Playwright, manual clicking | Microbrowser, .side tests, remote browser | — |
| Launch | Landing page, launch posts, Product Hunt | Lovable, Framer, ChatGPT, Typefully | Agents can write and test pages | A launch checklist project template |
| Grow | Weekly content, SEO, competitor watch | Cowork, Numa, HeyCatch, Semrush | Schedule (recurring agent tasks) | Marketing templates; link to analytics |
| Learn | Know what worked and do more of it | Spreadsheets, gut feel | Learnings with outcomes | Learnings from marketing results (clicks, signups) |
| Emotional | Feel in control, not scattered across ten tools | — | One window plus phone | Say this clearly in copy |

## 7. Competitive map

Axes buyers choose on: **where the work runs and who owns it** (hosted builder → your own machine and
code) and **how much it learns** (none → notes → checked learnings from outcomes).

| | Hosted, you rent it | Your machine, you own it |
|---|---|---|
| **Learns from outcomes** | — (Lovable plans growth but doesn't keep checked learnings) | **Open: Commonshell's spot** |
| **Notes-level memory** | Lovable, Replit, Cowork | Claude Code (auto memory), claude-mem |
| **No memory** | Bolt, v0, marketing agents (Numa, HeyCatch, BlogBurst) | Orca, Paradev, T3 Code, Emdash, Conductor (ending) |

Gaps nobody fills:
1. A local workspace that covers **build and growth**. Workspaces stop at code, and growth tools are hosted.
2. **Learning from results**, not just from coding sessions: which post, page or channel worked.
3. **Any agent, your accounts, your machine:** Lovable runs only on Lovable, and Cowork only on Claude.

## 8. Where Commonshell stands (19 Nov)

- **Product:** signed and notarized Mac app (0.1.1, auto-update working), phone app, Linux build
  merged. Features: tabs for Claude Code and other agents, worktrees, learnings with trust levels,
  research reuse, Projects with task context, Schedule, Microbrowser and .side tests, remote browser
  over P2P, teams.
- **Traction:** no external users we can measure. The site has no analytics. Desktop events in the last
  30 days: about 347 recalls served, 207 learnings recorded, 52 sessions started, 31 app opens. That is
  consistent with internal use. Phone app: about 32 visitors, 72% bounce.
- **Proof:** the "zero repeat lookups" claim still needs the head-to-head test behind it.

## 9. Positioning direction (to confirm, see questions)

> For solo founders who build with AI agents on a Mac, Commonshell is the workspace where your agents
> build your product *and* help you launch it, and remember what worked at every step. Unlike Lovable,
> your code, accounts and learnings stay on your machine, and it works with whichever agent you use.
> Unlike Claude Code or Orca on their own, it learns from what happened next, on the code and in the market.

Tagline options:
- Outcome: "Build it. Launch it. Remember what worked."
- Problem: "Stop re-teaching your agents, and stop guessing at marketing."
- Direct: "Your build-and-launch workspace, on your Mac."

## 10. Growth plan

### Phase 0: measure (this week)
1. Add analytics to commonshell.com (Analite, like the apps): visits, Download clicks, by source/UTM.
2. Track the funnel in the app: first open → first session → first learning recalled → back within 7
   days. Activation = first recalled learning used in a session.
3. Put a short "what are you building?" choice on first run (code / product launch / marketing),
   optional, to learn the real mix.

### Phase 1: the "build and launch" wedge (next 4–6 weeks)
1. **Launch kit project template:** a Projects goal pre-filled with launch tasks (landing page, Show HN
   post, Product Hunt, X thread, first-week metrics) that agents can work through, with acceptance
   criteria.
2. **Marketing templates for Schedule:** weekly competitor digest, content repurposing, SEO check of your
   own site with the Microbrowser.
3. **Learn from marketing results:** let a learning carry an outcome (e.g. "HN post: 40 signups",
   "LinkedIn post: 2"), so the next launch starts from what worked.
4. **Dogfood in public:** run Commonshell's own launch inside Commonshell and post the learnings weekly
   (build in public on X, Indie Hackers). It is the demo and the proof at once.

### Phase 2: channels (as Phase 1 lands)

| Channel | What | Why |
|---|---|---|
| Show HN | "Show HN: a Mac workspace where coding agents learn what worked" with the eval numbers | Technical founders; needs the head-to-head proof |
| r/ClaudeAI, r/ClaudeCode, r/SideProject | Short demo videos, not links | Where the beachhead talks about agents |
| X build in public | Weekly "what our agents learned launching Commonshell" | The persona's own habit |
| Product Hunt | After the launch kit ships, so the launch itself is the demo | Reaches founders and marketers |
| Comparison pages | "Commonshell vs Orca", "vs Lovable growth tools", "vs Claude Code alone" | Search intent from people switching |
| awesome-claude-code lists, MCP directories | List Commonshell and its MCP tools | Free, steady discovery |
| YouTube | "Ship and launch a SaaS in a weekend with agents" | Long-tail tutorials drive installs |

### Phase 3: monetise (after activation is proven)
Free core app. Paid **Teams** (shared learnings, P2P) per seat; Paradev's reported $60 per user per month
shows teams pay in this category. Test interest with "Notify me for Teams" before building billing.
Don't state prices until announced (brand.md).

### Metrics

| Metric | Target to aim for (set after a baseline) |
|---|---|
| Site → download | baseline in week 1 |
| Download → first session | > 60% |
| Activation (a recalled learning used in week 1) | > 40% of new installs |
| Week-4 retention | > 25% |
| North star | weekly active projects that used at least one recalled learning |

## 11. Risks

- **Anthropic builds it.** Auto memory, Remote Control and Cowork keep improving. Stay agent-neutral
  (Claude, Codex, Kiro) and own *learning from outcomes*, which a model vendor is unlikely to do across
  rival agents.
- **Lovable moves down-market into code ownership** (exports, local dev). Our edge is the local machine
  and any agent; keep it.
- **Too broad.** "Everyone who builds and markets" is not a beachhead. Win solo technical founders first.
- **Free competitors.** Orca is MIT and popular. Don't charge for what Orca gives away.
- **Mac-only limits reach.** Linux is merged; Windows would open most of segment D and E later.

## 12. To validate

1. Interview 8–10 solo founders who use Claude Code: how they market today, what they'd pay for.
2. Run the head-to-head against auto memory (needs the token go-ahead), and add a marketing task set.
3. Measure the site and app funnel for two weeks before choosing channels.
4. Check Orca's real star count and growth on GitHub, and Lovable's growth-tools adoption.

## Sources

- Solo founders: [Stripe: solo founding at an all-time high](https://stripe.com/blog/top-solo-founder-traits), [Stripe: Treasury for agents](https://stripe.com/newsroom/news/treasury-for-agents), [Solo Founder Index 2026](https://shipsquad.ai/blog/solo-founder-index-2026), [solopreneur statistics](https://autofaceless.ai/blog/solopreneur-statistics-2026)
- Lovable growth tools: [Lovable blog](https://lovable.dev/blog/introducing-growth-tools), [Growth tools docs](https://docs.lovable.dev/features/growth-tools), [Ads docs](https://docs.lovable.dev/features/ads), [SEO and AI search](https://docs.lovable.dev/features/seo-aeo), [AI Watch summary](https://ai-watch-blog.vercel.app/en/posts/2026-10-14-lovable-growth-tools/), [Hado SEO review](https://hadoseo.com/blog/lovable-seo-features-review-may-2026), [MeDo: built-in SEO agents compared](https://medo.dev/blog/built-in-seo-agents-medo-vs-lovable-vs-replit/)
- App builders: [Tech Insider: Replit vs Lovable vs Bolt](https://tech-insider.org/replit-vs-lovable-vs-bolt-new-2026/), [datarefs: AI app builder statistics](https://www.datarefs.com/statistics/ai/ai-app-builder/), [agentmarketcap: vibe coding boom](https://agentmarketcap.ai/blog/2026/04/13/agentic-web-development-platforms-bolt-replit-lovable-vs-coding-agents-2026), [SuperApp: Lovable vs Replit](https://superapp.dev/blog/lovable-vs-replit)
- Non-developer builders: [Hostinger: vibe coding statistics](https://www.hostinger.com/blog/vibe-coding-statistics/), [Tech Times: 63% non-developers](https://www.techtimes.com/articles/317077/20260524/vibe-coding-non-developers-63-users-now-have-no-coding-background-breaches-follow.htm), [20i survey](https://www.20i.com/blog/vibe-coding-survey/), [13labs demographics](https://www.13labs.au/blog/vibe-coding-demographics-2026)
- Claude Code adoption: [presenc.ai statistics](https://presenc.ai/research/claude-code-usage-statistics-2026), [serpsculpt statistics](https://serpsculpt.com/claude-code-usage-statistics/), [AgentConn: Codex vs Claude Code](https://agentconn.com/blog/codex-vs-claude-code-7m-users/)
- Anthropic: [Claude Code changelog](https://code.claude.com/docs/en/changelog), [Cowork changelog](https://claude.com/docs/cowork/changelog), [Releasebot: Claude Code November 2026](https://releasebot.io/updates/anthropic/claude-code), [Fortune: Cowork launch](https://fortune.com/2026/01/13/anthropic-claude-cowork-ai-agent-file-managing-threaten-startups/), [Coupler: Cowork for marketing](https://blog.coupler.io/claude-cowork-for-marketing/), [Techsy: Cowork for marketing ops](https://techsy.io/en/blog/claude-cowork-for-marketing-ops)
- Conductor alternatives: [Flavio Copes](https://flaviocopes.com/conductor-alternatives/), [Hashnode](https://hashnode.com/blog/conductor-alternatives), [agentastic.dev](https://www.agentastic.dev/alternatives/conductor), [SaaS City: shutdown dates](https://saascity.io/blog/conductor-joins-meta-agent-harness-shutdown-2026), [Orca: migrate from Conductor](https://onorca.dev/docs/migrate-from-conductor), [OpenAlternative: Orca](https://openalternative.co/orca), [developertoolkit.ai: agent shells compared](https://developertoolkit.ai/en/ecosystem/agent-tools/agent-shells/)
- Omnara: [runtimewire spotlight](https://runtimewire.com/article/startup-spotlight-omnara-agent-control-plane), [GitHub](https://github.com/omnara-ai/omnara)
- Marketing agents: [HeyCatch](https://heycatch.ai/), [Numa](https://numa.animiste.com/ai-marketing-agent), [BlogBurst roundup](https://blogburst.ai/blog/best-ai-marketing-tools-indie-hackers-2026), [Breyta comparison](https://breyta.ai/blog/best-ai-marketing-agents-founders)
- Commonshell usage: Analite, sites pathfinder-desktop and pathfinder-pwa, last 30 days, queried 19 Nov 2026 (sampled estimates).
