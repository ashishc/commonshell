# Metrics that make Commonshell better

Status: the Mac app, the phone web app and the Android and iPhone apps collect
events only after the person turns usage counts on (Settings → General → Privacy on
the computer, Settings on a phone). Settings → About lists what is counted.

## Principles

- **Each metric answers a question we would act on.** A number with no decision
  behind it is not collected.
- **Counts and fixed values only.** Event names come from a closed list, and props
  take short values from a closed list. Never a prompt, code, a file or session
  name, a learning's text, a team name, a path, or anything the person typed.
- **No per-person tracking.** Counts carry a random install ID, made only after the
  person opts in, and nothing about who they are. Ratios over the same window (for example
  "sessions started per app opened") are what we can report. See open decision 1.
- **Every number is an estimate.** Analytics Engine samples, so quote counts as
  "about N" and compare ratios, not small differences.

## What we want to know, and the metric that answers it

| Question | Metric | Built from |
|---|---|---|
| Do people start using it? | Installs, and installs per day | `app_opened` (desktop), `pwa_opened` (phone) with `display=installed` |
| Do they get to the first useful thing? | Sessions started per app opened | `session_started` / `app_opened` |
| Do they come back? | Active days per week; sessions per active day | `app_opened` and `session_started` by day |
| Is it saving them work? | Learnings recalled per session; research reused; searches skipped | `recall_served`, `research_reused` |
| Are the learnings any good? | Share of recalled learnings later marked failed or outdated | `learning_recorded` with `kind`; `learning_flagged` |
| Where do they get stuck? | Agent turns that end in error or interruption; permission prompts denied | `session_finished` with `outcome` |
| Is the phone link working? | Pairing success rate; phone sessions per week | `pair_attempted`, `pair_succeeded`, `pair_failed`, `message_sent` |
| Which features earn their place? | Use of each tab and panel | `tab_viewed` (phone); `panel_viewed` (desktop) |
| Does the team feature grow? | Teams created; members joined (bucketed) | `team_created`, `team_joined` |
| What does it cost to run? | Tokens per session (bucketed); model used | `session_finished` with `tokens` bucket and `model` |
| Which platforms need work? | Share of sessions and errors by platform and version | `platform` (`macos`, `windows`, `linux`, `pwa`, `android`, `ios`) and `version` on every event |
| What breaks? | Errors by kind; crashes | `error` with `kind` |

## Event catalogue

### Phone web app, and the Android and iPhone apps (collecting now)

The Android and iPhone apps send the same events to the same site, with the
platform `android` or `ios` (the web app sends `pwa`). They always send `pwa_opened`
with `display=installed`.

| Event | Props | Sent when |
|---|---|---|
| `pwa_opened` | `display`: `browser` or `installed` | the phone app starts |
| `install_prompt_shown` | `platform`: `iphone` or `other` | the install popup opens |
| `install_accepted` | none | the browser's install prompt is accepted |
| `pair_attempted` | none | a pairing link is opened |
| `pair_succeeded` | none | the Mac accepted the pairing |
| `pair_failed` | none | pairing failed |
| `tab_viewed` | `tab`: a bottom tab (`session`, `projects`, `browser`, `apps`) or an app opened from Apps (`schedule`, `memory`, `team`, `files`, `usage`, `settings`) | a tab or app is tapped |
| `message_sent` | none | a message reaches a session |

Analite's `tracker.js` isn't used: the page holds the phone's private key, so it loads
no script from another site. There are no pageviews.

### Mac app (opt-in; counted and sent every 5 minutes)

The app adds its version and platform (`macos`, later `windows`, `linux`) to every event.

| Event | Props | Sent when | Status |
|---|---|---|---|
| `app_opened` | none (version and platform added) | the app starts | collecting |
| `learning_recorded` | `kind`: `worked`, `failed`, `decision`, `environment`, `note` or `procedure` | a learning is stored | collecting |
| `recall_served` | `learnings`: bucket | learnings are given to an agent | collecting |
| `research_reused` | none | a stored research answer is used instead of a web search | collecting |
| `microbrowser_run` | `outcome`: `pass` or `fail` | a browser test finishes | collecting |
| `panel_viewed` | `panel`: `sessions`, `schedule`, `memory`, `knowledge`, `library`, `team` or `settings` | a panel is opened | collecting for Settings, Knowledge and Team |
| `session_started` | none | a coding-agent session starts | collecting |
| `turn_finished` | `outcome`: `done` or `exited` | an agent finishes a turn, or its session closes mid-turn | collecting |
| `learning_flagged` | `reason`: `wrong` (`outdated` is not counted yet) | a learning is graded wrong after an agent checks it | collecting |
| `team_created`, `team_joined` | none | a team is created here, or this Mac joins one | collecting |
| `error` | `kind`: a fixed list of error families | an error reaches the person | planned |

Not counted yet, and why: tokens and model per turn (the session events do not carry
them), turn length, and `outdated` flags (no screen marks a learning outdated yet).

Buckets are fixed ranges such as `0`, `1-5`, `6-20`, `21+`, so no exact count of
someone's work leaves the app.

Switching off: Settings → General turns counting off at once, deletes the install ID
and clears what is waiting to be sent. Settings → About lists the same events the app counts; keep the
two in step when an event is added.

## Not collected, ever

- Prompts, replies, learnings' text, reasons and fixes.
- File, folder and project names, paths, URLs a person visited.
- Session and team names, invite links, keys and tokens.
- Anything from the team's shared memory.
- Any identifier that links events to a person.

## Open decisions

1. **Install id.** A random id generated on first run, kept only on the machine,
   would allow retention and per-install funnels. It is a pseudonymous identifier
   and changes what we can promise, so it needs an explicit yes or no.
2. **Consent. Decided 2026-12-03, for the open-source release: opt-in everywhere.**
   Off by default in the Mac app, the phone apps and the browser extension, with a
   switch in each. This replaces "always on" (2026-11-22). Numbers will be lower and
   skewed towards people who opt in; compare ratios, not totals, across that date.
3. **Retention for raw events.** Analite keeps raw data for 90 days and rolls up
   daily into D1. Decide whether the 90-day window is enough for the decisions
   above.

## Targets (to set after a month of data)

Set these once we have a baseline: sessions per active day, learnings recalled per
session, share of sessions ending in error, pairing success rate, and cost per
session.
