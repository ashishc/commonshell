# CSPA: Commonshell personal assistant (design)

Status: **version 1 built**, 2027-01-02. What differs from this design is in [As built](#10-as-built). Mockups: [main window](ui/cspa-mockup.html), [checklist](ui/cspa-checklist-mockup.html).

## 1. In short

You talk to one window. CSPA keeps your projects, writes the prompts, keeps Commonshell agents working until each project is finished, and interrupts you only for a decision that is yours.

**The core idea:** CSPA keeps track of what you already know and tells you only what's missing.

**It is possible, and most of it exists.** Sessions, schedules, projects, phone link and web push are in the app today. Missing: a loop that continues unfinished work, a gate that holds in "Allow everything" mode, and the single window.

Three layers, each doing only its job:

| Layer | Does | Never does |
|---|---|---|
| **Supervisor** (Rust, no model) | Watches sessions, sends the next prompt, enforces gates, budgets and notifications | Guess |
| **CSPA** (small, cheap model) | Works out which project you mean, writes the brief, answers "how is it going" | Read code, run commands, make technical choices, approve anything |
| **Worker** (Commonshell agent) | Plans, decides, codes, tests, reports | Pass a gate without you |

## 2. What you see

One pinned window, the same on the Mac and the phone:

1. **Needs you**: one card per decision. A question, a recommended answer, up to 3 buttons.
2. **Projects**: one line each: name, progress, what is happening now.
3. **One chat box** for every project.

Limits are enforced in code, not requested in a prompt:

| Item | Limit |
|---|---|
| Project line | 90 characters |
| CSPA reply | 2 lines, then "Details" |
| Decision | 1 question, 140 characters, at most 3 options, 1 recommended |
| Progress messages | None. The project line changes in place |

**Many projects, one chat.** Each message gets a project chip. CSPA picks the project by name, then by the card you are replying to, then by the last one discussed. If it is still unsure it shows the likely projects as chips to tap; it never guesses on an instruction. Tap the chip to correct it.

### Closing the gap

Every update is **what is true now, minus what you already know.** If nothing is left, CSPA says nothing.

**How it knows what you know**

| Signal | Counts as known |
|---|---|
| You said it, decided it, or did it yourself (merged on GitHub, edited the file) | Yes |
| It was on your screen while you were using the window, or you opened it | Yes |
| A notification was sent but not opened | No |
| It isn't sure | No, but it waits for the next catch-up and never pings you |

**What it does with the gap**

| The gap | What you get |
|---|---|
| Changes what you should do | A card and a notification |
| Contradicts something you believe | A correction, before anything else in the reply |
| Finished, or the plan changed | One line in the catch-up |
| Anything else | Nothing. It's under Details if you look |

**Four moments where it shows**

1. **Coming back.** At most 3 lines: "Since last night: French is live on the website. Shop is waiting for you." They go once read. Nothing new, no message.
2. **A decision.** The card adds the one fact you're missing: "New since you asked: partial refunds change the database." It skips what you already know.
3. **A wrong assumption.** You write "now that refunds are live, email customers". It answers: "Refunds aren't live yet. They're waiting for your merge. Email after that?"
4. **A question.** "How's the shop?" gets what changed since you last looked, not the whole story.

**The gap runs both ways.** You also know things the worker doesn't: the refund policy, who the customers are, what you tried before. CSPA looks in your past answers, learning memory and the project first, and asks only for what is still missing. It asks once and keeps the answer.

**It learns from you.** Each catch-up line has "Knew that" and "Tell me more" in its menu. They adjust what counts as worth telling, per project. You can see and clear what CSPA thinks you know; it stays on this Mac.

**Who does it.** The supervisor works out the gap from a table of facts, each with when it happened and when you learned it. The model only puts it into words. Workers supply the facts: `project_report` lists what changed and why it matters to you.

### The project checklist

Mockup: [`ui/cspa-checklist-mockup.html`](ui/cspa-checklist-mockup.html). Tap a project and its checklist opens under its line, in the same window.

**It answers three questions at a glance:** what is happening now, what is left, and what you owe.

**Steps are results, not chores.** "Partial refunds work", not "Refactor RefundService". 3 to 9 steps, 60 characters each. The worker's technical subtasks stay under Details.

| Order | Step | Looks like |
|---|---|---|
| 1 | Yours ("Send the refund policy text") | Square, "You" tag |
| 2 | Now | Filled dot, time so far |
| 3 | Next, in order | Empty dot |
| 4 | Finished | Folded into "4 done" |

**A tick means it was checked.** A worker can't tick its own step: a fresh session checks it first. Tapping a finished step shows one line of proof, "See it" (screenshot, page or PR) and "Not right", which reopens the step with your reason.

**Changing it**

| You | What happens |
|---|---|
| Type in "Add a step", or say it in chat | Joins the end of the list |
| Drag a step | Changes what is worked on next; the current step finishes first |
| Swipe right / left (Space / Delete on the Mac) | Done / skip, with Undo for 5 seconds |
| Tick one of yours | The worker gets it at once |

**When the worker changes it**

- New steps appear with an "Added" tag and no notification. The count shows it honestly: "4 of 7" becomes "4 of 8".
- Removing a step or weakening what it promises needs your yes, on a card.
- Work starts without waiting for you to approve the list. You can edit it at any time.

**Your steps get chased, not just listed.** If one blocks the work, it moves up to "Needs you" and follows the notification rules in section 6. If not, it waits quietly in the list.

No percentages and no finish dates: step sizes differ, and a wrong date is worse than none.

**Two layouts considered.** A (recommended) opens in place, so progress stays with its project. B is one list across projects, sorted by who acts next; "Needs you" already covers its best part.

**No model needed** for the project list, "status", pause, resume or answering a card. They read the database, so they are instant and free.

## 3. How work reaches the finish line

```
you ─► CSPA writes brief ─► worker plans tasks + "done means" ─► works on one task
                                      ▲                                │ report
                                      │                                ▼
                         next prompt ◄── supervisor ──► done? ─► fresh session checks it ─► Done
                                                    └─► needs you? ─► card + phone
```

**The report.** A worker ends each turn by calling a new MCP tool, `project_report`:

```json
{ "state": "continue | needs_decision | blocked | done",
  "headline": "Checkout tests pass, starting refunds",
  "evidence": "npm test: 41 passed",
  "next": "Add the refund endpoint",
  "changes": [{ "what": "Partial refunds change the database", "matters": "decision | plan | result | none" }],
  "decision": { "question": "...", "options": ["..."], "recommended": 0, "why": "..." } }
```

The headline *is* the project line, so progress needs no summarising model. If a turn ends with no report, the supervisor asks once, then marks the project stalled.

**The scheduler prompt.** Each project has one, filled in from the database by a template:

```
Project: {title}. Done means: {criteria not yet met}.
Last report: {headline}. Next: {next}. Your decisions so far: {answers}.
Continue with one task. Check it by running it. Decide technical questions yourself.
Ask only for: {gates}. Finish with project_report.
```

It is sent when:

- a turn ends with `continue`: at once
- you answer a card: at once, with your answer
- a usage limit resets: at the reset time
- a session dies or the Mac wakes: on the next check
- the project waits on something outside (CI, a review): at the time the worker asked for
- you set a time ("every weekday at 9"): then

**One session per task.** A new task starts a fresh session with the project's state; a long conversation gets slower and dearer. Work happens in a git worktree.

**"Done" is checked.** A worker saying `done` starts a fresh session that runs every "done means" item and reports pass or fail. Failures go back as the next prompt. Anthropic's work on long-running agents names early "finished" claims and untested features as the main failures; a separate check addresses both.

**It cannot loop forever.** After 5 turns with no new item met, a fresh session rethinks the approach. After 5 more, you get a card. Each project also has a daily turn limit (default 60), and 2 projects run at once.

## 4. Writing good prompts

CSPA turns "add refunds to the shop" into a brief with fixed parts: **goal, done means, limits, context, what to report**. It asks you a question only if the goal can't be tested without the answer.

- CSPA fills in *what* you want. The worker chooses *how*, after reading the code.
- Context comes from the project record and learning memory, not from CSPA's opinion.
- You see one line ("Refunds: full and partial, tests pass, PR open. Starting."). The full brief is under Details.

## 5. What needs you

| Always asks | Goes ahead |
|---|---|
| Merge or push to the main branch | Commit, push a feature branch, open a PR |
| Pay, subscribe, or use a paid resource | Install dependencies, run tests |
| Publish, deploy, release | Local builds and previews |
| Message other people | Read the web |
| Delete what can't be restored, force-push | Edit files in the worktree |
| Use credentials, accept legal terms | |
| Change what "done" means | Every technical choice |

**Today's gap.** The app has a grader (`cs-session/src/grade.rs`), but "Allow everything" skips it entirely, and this Mac uses that mode. The grader also treats a feature-branch push and a push to main alike (both G4), and a local `git merge` as ordinary (G3).

**The fix.** A `PreToolUse` hook on CSPA's worker sessions, with its own rules by *effect*. Tested today on Claude Code 2.1.358 with `--dangerously-skip-permissions`: the hook blocked the marked command, and an unmarked one ran.

1. The hook blocks the action and opens a card. The worker carries on with other work.
2. You approve on the Mac or phone.
3. The approval covers that exact command, folder and commit, once, for 1 hour. New commits after you approve mean a new card.
4. The supervisor tells the worker to retry.

Only a tap on a card approves. CSPA's model has no approve tool, so text in a web page or a worker's report can't talk it into one.

**What this cannot promise.** The hook reads commands. A merge hidden in a script, or a "Pay" button clicked in a browser, can get past it. So also:

- **Merges: a lock on GitHub.** Branch protection alone isn't enough: a worker using your GitHub login can merge its own PR when no review is required. Instead, main requires a `cspa/approved` check on the exact commit. Commonshell posts it after your tap, and workers get a limited GitHub token that can push branches but can't post checks or change rules. CSPA offers this at project setup.
- Payments: workers get no saved cards or payment credentials, and browser tools are blocked on known checkout pages.
- Only Claude Code workers in version 1. Other agents wait until their hook passes the same test.

## 6. Notifications

| Event | Phone |
|---|---|
| Decision needed, and you don't know yet | At once |
| Stalled or out of budget | At once |
| Project finished | Once |
| Progress, task finished, CI passed | Never |

- **Example:** "Shop · Merge refunds to main? 41 tests pass." Tapping opens that card.
- Decisions within 60 seconds of each other arrive as one.
- Unanswered: one reminder after 2 hours, then one the next morning. Then it stays on the list.
- Quiet hours 22:00–08:00, held until morning.

Web push already works on iPhone (home-screen app, iOS 16.4+) and Android. It needs four changes:

| Today | Change |
|---|---|
| A push expires after 1 hour, so a phone that is offline longer misses it | 24 hours for decisions |
| Nothing goes to the phone while the Mac window is focused, even if you walked away | Send it if unanswered after 3 minutes |
| A tap opens the session | A tap opens the decision card |
| One notification slot per session | One per decision, withdrawn from the list when answered elsewhere |

Android can show buttons on the notification; Safari does not support them. Both open the card first, so you always see what you approve.

**Limit:** work and notifications stop while the Mac sleeps. The app already keeps it awake on mains power. A closed lid or battery pauses projects; they resume on wake and the project line says so.

## 7. Building it

New crate `crates/cs-assistant`, run by the desktop app beside the scheduler.

| Need | Reuse | Add |
|---|---|---|
| Projects, checklist | `cs-core` goals, tasks, criteria and attempt notes (the proof); `SwipeRow`; the Projects screen's add and history | Owner, "Added" tag, proof link, reorder (no call for it today) |
| Start, prompt, watch workers | `Manager::create_worktree`, `send`, `SessionEvent::Status` | Loop on "turn ended" |
| Time-based starts | `schedule.rs` limits and allowed hours | Interval and "resume at" triggers |
| Usage limits | `Manager::limited`, `limit` | Resume at reset |
| Worker → app | the `live.sock` channel `notify_user` uses | `project_report` |
| Gates | hook wiring in `cs memory hook` | `cs gate`, effect rules, one-time approvals |
| Phone | paired link, web push | one `assistant` phone command |
| CSPA model | `claude -p`, no built-in tools, only CSPA's own | Haiku, on your Claude login |

New tables in `commonshell.db`, on this Mac only (not synced): `assistant_projects` (goal, folder, state, headline, next, session, budget), `decisions` (question, options, action hash, answer, expiry), `assistant_steps` (task, owner, who added it, proof link), `assistant_facts` (what changed, how much it matters, when it happened, when and how you learned it), `assistant_messages`. The goals tables don't change.

CSPA's model runs only when you type something that isn't a button. A project can run all day without calling it.

**Why not what already exists?**

| Option | Why it isn't enough alone |
|---|---|
| Claude Code `/loop` | Needs its session open; expires after 30 days; one session |
| Claude Code `/goal` | Good per-turn check, but it judges only the transcript, for one session |
| Claude Code agent view | Closest to this screen, but permission prompts can't be answered from its summary panel |
| Commonshell Schedule | Starts a fresh session at a time; doesn't know if the work is finished |
| One big model doing everything | Your chat fills with code, costs more, and mixes up projects |

## 8. Order of work

Gates come first: nothing runs unattended before they hold.

| PR | Delivers | Proof |
|---|---|---|
| 1. Gates | Hook, decisions, one-time approvals, the GitHub lock | In "Allow everything", merge and push to main are blocked; a feature push isn't; an approval can't be reused; a merge hidden in a script is refused by GitHub |
| 2. Loop | Reports, scheduler prompt, done check, budgets | A 3-task test project finishes with no typing; killing the app mid-task resumes it |
| 3. Window | Mac and phone screen, chat, project chips, checklist, catch-up | `.side` tests; 3 projects in one chat; a fact you've seen is never repeated, and an unseen one always reaches the catch-up |
| 4. Phone | The four push changes, reminders, quiet hours | Real iPhone and Android, app closed |
| 5. Prompts | Brief quality, tuned on real projects | 20 saved requests, scored before and after |

PR 1 and the phone command touch credentials and pairing, so they are flagged security-sensitive, as `AGENTS.md` asks.

**Success looks like:** under 3 interruptions per project per day, each one a real decision; you can say where every project stands within 10 seconds of opening the window; no gated action ever runs without a tap; you rarely press "Knew that", and rarely ask for something CSPA should have told you.

## 9. Your call

1. **Feature-branch pushes and opening PRs without asking?** Recommended: yes, or every task interrupts you.
2. **Checklist layout A?** Recommended: yes.
3. **Build PR 1 next?** Recommended: yes.

Everything else has a default above that can change in Settings.

## 10. As built

**Left out of version 1**

- **The GitHub lock** (the `cspa/approved` check and a limited worker token). Until it exists, a merge hidden inside a program the gate can't read is not stopped.
- Blocking browser tools on checkout pages. Workers still get no payment details, and commands that pay are gated.
- "Every weekday at 9": the Schedule screen does that. A worker can ask to be woken after a number of minutes.
- Swipe on the phone's checklist. It has buttons: Done, Skip, Do this next. The Mac also has drag.
- The native phone app. The web app on the home screen has the assistant.

**Decided while building**

- Records are in their own `assistant.db`, with their own steps. The goals tables are untouched.
- The worker's hook is `cs gate || exit 2`: only exit code 2 blocks, so a gate that crashes also blocks.
- Each worker's folder is fixed when it starts (`CS_GATE_ROOT`).
- The gate allows what is clearly safe by itself and sends the rest to the app, which judges the raw call again. A worker can't describe its own action on a card. App closed means no.
- Approvals live only in the app's memory, and come only from the window or a paired phone. Nothing sent over the local socket approves anything. Restarting the app forgets them.
- An approval covers the tool, its exact input, the folder and the commit, once, for an hour. `gh pr merge` must name the pull request and its commit (`--match-head-commit`).
- "Tell me more" shows the worker's own words; no model runs.
- The phone asks for changes every 5 seconds while it is on screen.

## Sources

Read 2026-12-31: Claude Code docs on [scheduled tasks](https://code.claude.com/docs/en/scheduled-tasks), [goal](https://code.claude.com/docs/en/goal), [agent view](https://code.claude.com/docs/en/agent-view), [hooks](https://code.claude.com/docs/en/hooks), [permission modes](https://code.claude.com/docs/en/permission-modes); Anthropic on [long-running agents](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents) and [multi-agent systems](https://www.anthropic.com/engineering/multi-agent-research-system); [MDN browser data](https://github.com/mdn/browser-compat-data) for notification buttons. Limits such as 5 turns, 60 turns a day and 2 hours are starting guesses, to be tuned in PR 2 and 4.