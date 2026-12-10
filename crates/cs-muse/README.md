# cs-muse: connect an AI agent to Commonshell

`cs-muse` lets an AI agent (Muse, or any agent that can run a program or an
MCP server) hand tasks to a Commonshell Mac and read the results, as a peer on
the same encrypted P2P link the phone uses. There is no server and no hosted
API. See [P2P_PROTOCOL.md](../../P2P_PROTOCOL.md) §5 for the protocol.

The Mac lets an agent submit tasks and read **its own** results, nothing
else. Each task opens as a tab named `<agent>: <title>`; the person approves
Claude's tool use on the Mac or phone as usual.

## Needs

- One native binary, no runtime or other dependencies (macOS, Linux).
- Commonshell on the Mac with the agent protocol (this release or later). Tasks
  open as chat tabs, whether the Mac is in Chat or Terminal mode.

## Connect

Either with a pairing code (someone at the Mac):

```sh
# Mac: Settings → Phone → Copy pairing code (one use, 10 minutes)
pbpaste | cs-muse pair --name Muse      # or COMMONSHELL_PAIR_CODE=… cs-muse pair
```

or by key, without a code (like SSH `authorized_keys`):

```sh
cs-muse init --mac <the Mac's peer ID>  # prints this agent's public agent_id
# On the Mac, add {"id": "<agent_id>", "name": "Muse", "added_at": "<RFC 3339>"}
# to ~/.commonshell/sync/agents.json (mode 0600).
```

The agent's private key is kept in `~/.config/commonshell-muse/identity.json`
(mode 0600; `CS_MUSE_HOME` or `--home` to move it). Keep it secret. The
pairing code is read from stdin or the environment, never the command line,
and is never printed or logged.

## Behind a proxy

If the agent's network only allows an HTTP proxy (no UDP), set `https_proxy`
(or `http_proxy`, `user:password@` included if needed): `cs-muse` reaches the
Mac through the relay over the proxy, still end-to-end encrypted.

## Use

```sh
cs-muse ping                                    # reach the Mac; direct or relay
cs-muse run --title "Fix the build" --prompt "…" --context "…"   # prints the result
cs-muse run --agent antigravity --title "…" --prompt "…"         # run on Antigravity (auto|claude|antigravity)
cs-muse submit --title … --prompt …             # {task, status} without waiting
cs-muse run --continue <task> --prompt "…"     # follow up in the SAME session as <task>
cs-muse status <task> [--wait] [--approve]
cs-muse run --approve --title … --prompt …      # allow the task's prompts yourself (if granted)
cs-muse answer <task> allow|deny [--request <id>]  # answer one prompt the task waits on
cs-muse tasks
cs-muse close <task> [--force]                  # you decided it's done: close its tab (whole --continue chain)
```

As an MCP server (stdio), for the agent to call:

```json
{ "mcpServers": { "commonshell": { "command": "/path/to/cs-muse", "args": ["mcp"] } } }
```

Tools: `commonshell_run_task`, `commonshell_submit_task`,
`commonshell_task_status`, `commonshell_answer_prompt`, `commonshell_close_task`,
`commonshell_list_tasks`.

`--agent <auto|claude|antigravity>` (MCP: `agent`) picks who runs a new task.
The default `auto` starts with Claude Code and hands the task over to
Antigravity if Claude hits its usage limit; `claude` or `antigravity` runs
that one only. Follow-ups stay with the task's agent.

`--continue <task>` (MCP: `continue_task`) sends the prompt into that task's
existing session on the Mac, the same agent, tab and conversation, so it
remembers the earlier work; it prints a new task id for the follow-up (any id
in the chain can be continued). Without it, each task starts a new session.

The Mac never closes a task by itself. Tabs stay open after they're done
until you close them with `close <task>` (MCP: `commonshell_close_task`). Close
a chain only when the whole chain is finished, since all its tasks share one
session. It works only on tasks you submitted. A task still working on a turn
is refused unless you pass `--force` (MCP: `force: true`), which stops that
turn first.

A task asks before each tool use, and by default the person answers on the
Mac or phone. If they grant this agent `"approve_prompts": true` in
`~/.commonshell/agents/access.json` on the Mac, the agent may answer them
itself: `answer <task> allow|deny` (MCP: `commonshell_answer_prompt`), or
`run --approve` / `status --wait --approve`, which allow each prompt as it
comes (MCP `commonshell_run_task` does this unless `approve: false`). The Mac
still refuses "allow for the session", risky commands above its
`approve_up_to` (G3 by default: no push, publish or writes outside the task)
and blocked ones (`rm -rf`, `sudo`, credentials …); those keep waiting for the
person. Every answer is in the Mac's `agents/audit.jsonl`.

## Remove an agent

Delete its entry from `~/.commonshell/sync/agents.json` on the Mac. It is cut
off at once; its tabs stay.

## Claude Desktop extension

`sh scripts/build-muse-extension.sh` builds `target/muse-extension/commonshell-muse-<version>.mcpb`
(macOS universal, Developer ID signed; needs the `mcpb` CLI from `npm i -g @anthropic-ai/mcpb`).
Open the file in Claude Desktop to install it, paste a pairing code (Settings → Phone → Copy
pairing code) into its **Pairing code** setting, and the first tool call pairs. Once paired
the code is ignored. The manifest is `extension/manifest.json`.
