# Customization: let everyone shape Commonshell with AI (proposal, 19 Nov 2026)

## Why

With agents, people expect to *ask* for the tool they want instead of waiting for us to ship it:
"show my Stripe MRR next to my sessions", "a button that runs my launch checklist", "a panel with
this week's signups". Lovable lets people build apps; Commonshell can let people build **their own
Commonshell**. This is also the base for the planned marketplace (task 6srqtc, grid icon reserved):
what people make for themselves is what they later share.

## Principles

1. **Made by asking.** Every kind of customization can be created by describing it to an agent in a
   Commonshell tab. Hand-editing is possible, never required.
2. **Outside the app, so updates never break it.** Customizations live in `~/.commonshell/custom/`
   (not in the app bundle), so auto-updates (0.1.1+) keep them, and a broken one can't damage the app.
3. **Desktop and phone from one definition.** Custom apps talk to Commonshell through the same narrow
   API the phone uses (`PHONE_COMMANDS` in crates/pf-remote/src/lib.rs), so each one works on the Mac and
   over the encrypted P2P link on the phone without extra work.
4. **Least privilege, visible to the person.** Each customization declares what it needs (read
   sessions, run a prompt, read the Projects list, call api.stripe.com). The person approves those scopes
   once; anything not declared is refused.
5. **Undo is one click.** AI-made changes go wrong. Every save is a version; "Turn off" and "Go back
   to the previous version" are always there, and holding ⌥ at launch starts with all customizations off
   (safe mode).

## Four levels, from simplest to most powerful

| Level | What people make | Stored as | Example |
|---|---|---|---|
| 1. Look | Theme colours, fonts, text size, density, which buttons show in the title bar | `theme.json` | "Make it look like Solarized, hide Team" |
| 2. Actions | Buttons and slash commands that send a prompt, start an agent with a setup, or run a schedule | `actions/*.json` | "A Ship button: run tests, update CHANGELOG, open a PR" |
| 3. Templates | Project templates (goal + tasks + criteria), schedule templates, session setups (agent, folder, prompt, app URL) | `templates/*.json` | "Launch kit", "Weekly SEO check" |
| 4. Apps | Small web apps that appear in the Tools menu on the Mac and the app list on the phone | `apps/<id>/` (manifest + HTML/JS/CSS) | "MRR panel", "Signups this week", "Competitor watch" |

Levels 1–3 are data, safe to share as plain files. Level 4 runs code, so it gets the sandbox below.

## Custom apps (level 4)

**Manifest** (`apps/<id>/app.json`):

```json
{
  "id": "mrr-panel",
  "name": "MRR",
  "icon": "chart-line",
  "version": 3,
  "entry": "index.html",
  "where": ["tools", "phone"],
  "scopes": ["sessions:read", "projects:read", "prompt:send", "net:api.stripe.com"],
  "secrets": ["STRIPE_KEY"]
}
```

**Runtime:**
- Shown in a sandboxed iframe (`sandbox="allow-scripts"`, its own origin, strict CSP). No Tauri access
  and no file system access.
- A small `commonshell` object is posted into the frame (`postMessage` bridge): `sessions.list()`,
  `projects.goals()`, `prompt.send(sessionId, text)`, `notify(text)`, `storage.get/set` (per app),
  `fetch(url)` (only to declared hosts, proxied by the Mac so keys stay out of the page).
- The bridge checks each call against the manifest's scopes and the phone allow-list, and logs it
  (shown in Settings → Customize → the app → Activity).
- Secrets (API keys) are kept in the macOS keychain, entered by the person, and added by the Mac's
  proxy. The app's code never sees them.

**Creating one ("Make an app"):**
1. Tools → Customize → "Make an app", or just ask in any tab: "make me a panel that shows…".
2. Commonshell opens an agent tab in `~/.commonshell/custom/apps/<id>/` with a skill that knows the
   manifest, the bridge API and the rules (the same way the agent already gets the Microbrowser note).
3. The app appears live as the agent writes it (hot reload), with a preview frame beside the chat.
4. On first open the person approves its scopes. Each later save is a new version.

## Sharing (after levels 1–4 work locally)

1. **Export/import a file** (`.csapp`, a signed zip): share by message or link.
2. **Team sharing:** send to a team over the existing P2P team link (pf-team); members see "Ana shared
   MRR panel (needs: sessions:read, net:api.stripe.com)" and approve it themselves.
3. **Marketplace** (task 6srqtc): a public catalogue with review, signing and install counts. Learnings
   could ride along ("this app's builder learned: Stripe test keys start with sk_test").

## What we build first (proposal)

| Step | Scope | Size |
|---|---|---|
| 1 | Settings → **Customize** page; `~/.commonshell/custom/` folder; theme.json (level 1) | small |
| 2 | Actions (level 2): title-bar buttons and `/commands` that send prompts or start set-up sessions | small–medium |
| 3 | Templates (level 3): save any project, schedule or session setup as a template; ship "Launch kit" as the first one (market analysis, Phase 1) | medium |
| 4 | Custom apps runtime (level 4): manifest, sandboxed frame, bridge with scopes, Tools menu + phone app list, versions and safe mode | large |
| 5 | "Make an app" agent flow with live preview | medium |
| 6 | Export/import, then team sharing, then marketplace | later |

Steps 1–3 are mostly UI plus JSON files and give quick wins; step 4 is the real platform work and
should get a security review before release.

## Risks

- **Security:** custom apps are code written by an AI from a person's request, or by someone else.
  Hence the sandbox, declared scopes, proxied network with keychain secrets, signed packages for sharing,
  and an activity log.
- **Support load:** "my app broke after an update". The bridge API gets a version; apps declare which
  version they need, and old versions keep working for a while.
- **Clutter:** too many buttons and panels. Customize lets people hide and reorder everything, including
  our own items.

## Open questions

1. Should the phone also be able to *make* apps (by asking an agent on the Mac), or only use them?
2. Is level 4 for everyone at launch, or behind an "Experimental" switch first?
3. Should custom apps be able to read file contents in session folders (more useful, more risk)?
