# Security

## Report a problem

**Please don't open a public issue.** On this repository's page, go to
**Security → Report a vulnerability**. Only you and the maintainer see it.
Or email [ashish@commonshell.com](mailto:ashish@commonshell.com).

Useful to include: the version (Settings → About), your system, what an attacker
needs to start with, what they get, and the steps. Leave out real pairing codes,
keys and other people's data.

## What happens next

- **You get a reply within 3 working days**, from a person, saying whether it was
  understood and what happens next.
- Serious problems come before everything else: someone getting in without being
  paired, an agent running something nobody approved, or a key or session leaking.
- You are told when a fix is out, and credited if you want to be. Please hold
  publication until then, or for 90 days, whichever comes first.

Other issues are triaged once a week. This is a small project: **not everything
reported will be fixed**. If something won't be, the reply says so and why, so
you can decide what to do.

There is no bug bounty.

## Supported versions

Only the newest release gets fixes.

## In scope

The desktop app, the `cs` command, the phone web app, the browser extension and
its MCP server, pairing, sync, team sharing, and what a paired phone or agent can
do. [THREAT-MODEL.md](THREAT-MODEL.md) says what is meant to hold, and what is
known not to be protected.

Out of scope: problems in Claude Code or another agent itself (report those to
their makers), in iroh or n0's relays, anything that needs an already
compromised computer, and what an agent does after you chose YOLO mode.

## If you think you are affected now

1. Settings → Phone: remove every device you don't recognise.
2. Settings → Permissions → Tasks from AI agents: turn off "I run every agent I
   pair myself". Every agent is refused at once.
3. Quit Commonshell. Nothing can reach it while it isn't running.
