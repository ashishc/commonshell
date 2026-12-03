#!/usr/bin/env python3
"""Keep Muse's todos.md and the Commonshell project "Ashish Todo List" in sync.

The project lives in the Commonshell Projects store on this Mac (the same
goals/tasks store the Projects tab on the Mac and the phone shows). This script
talks to it only through a short-lived local `cs serve --no-sync` on 127.0.0.1,
the app's own API, never the database file directly. No server, no cloud: Muse
reaches this Mac over the encrypted cs-muse link and runs this script there.

Commands:
  export            print the project as todos.md (also written to todos.md here)
  import FILE|-     apply Muse's todos.md to the project, then export
  seed FILE         create the project from a todos.md (once; refuses if it exists)

Each item carries its task id as a trailing <!-- cs:ID --> comment. Lines
without one are new items. Changes are merged three ways against the state
from the last sync (state.json), so an edit on either side wins over "no change"
on the other:
  - checked in todos.md, open in Commonshell      -> marked done in Commonshell
  - done in Commonshell (Ashish checked it)        -> exported as [x]
  - Muse unchecks an item that was [x] last sync   -> reopened in Commonshell
  - Muse edits an item's text                      -> task renamed
  - Muse deletes an item that was there last sync  -> task cancelled (not deleted)
  - items Ashish adds or edits in Commonshell      -> exported to Muse
"""
import fcntl
import glob
import json
import os
import re
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
STATE = os.path.join(HERE, "state.json")
MIRROR = os.path.join(HERE, "todos.md")
PROJECT_TITLE = "Ashish Todo List"
PROJECT_DESC = (
    "Muse's todo list for Ashish, kept in sync both ways with Muse's todos.md.\n"
    "Check off, add or edit items here; Muse picks the changes up on its next check "
    "(every 2 hours) over cs-muse. Sync script: ~/.commonshell/todo-sync/todo_sync.py "
    "(README.md next to it). Done items stay done; removed items are cancelled, not deleted."
)
NEW_SECTION = "Added in Commonshell"
ITEM = re.compile(r"^\s*[-*]\s+\[( |x|X)\]\s+(.*?)\s*(?:<!--\s*cs:(\w+)\s*-->)?\s*$")
TITLE = re.compile(r"^\[(.+?)\]\s+(.*)$")


# ---------- finding the cs binary ----------

def running_apps():
    """Commonshell.app bundles the desktop app is running from (not `cs` processes)."""
    try:
        ps = subprocess.run(["/bin/ps", "-axo", "command="], capture_output=True, text=True, errors="replace")
    except OSError:
        return []
    found = re.findall(r"^(/.*?/Commonshell\.app)/Contents/MacOS/Commonshell(?:\s|$)", ps.stdout, re.M)
    return list(dict.fromkeys(found))


def built_apps():
    """Commonshell.app bundles built in the pathfinder checkouts, newest build first."""
    target = os.path.expanduser("~/code/pathfinder*/target")
    bundle = "bundle/macos/Commonshell.app"
    apps = [a for depth in ("*", "*/*") for a in glob.glob(f"{target}/{depth}/{bundle}")]

    def built(app):
        try:
            return os.path.getmtime(f"{app}/Contents/MacOS/Commonshell")
        except OSError:
            return 0
    return sorted(apps, key=built, reverse=True)


def find_cs():
    """The `cs` to run. Rebuilds and cleans move the app, so look it up every time:
    $CS_BIN, the running app, an installed app, then the newest local build."""
    override = os.environ.get("CS_BIN")
    if override:
        if os.path.isfile(override) and os.access(override, os.X_OK):
            return override
        sys.exit(f"todo_sync: CS_BIN is not an executable file: {override}; nothing changed")
    installed = ["/Applications/Commonshell.app", os.path.expanduser("~/Applications/Commonshell.app")]
    for app in running_apps() + installed + built_apps():
        cs = f"{app}/Contents/Resources/bin/cs"
        # cs is a wrapper script around the app binary, so both have to be there.
        if all(os.access(p, os.X_OK) for p in (cs, f"{app}/Contents/MacOS/Commonshell")):
            return cs
    sys.exit("todo_sync: can't find Commonshell's cs binary; nothing changed. Looked at the running app, "
             "/Applications, ~/Applications and ~/code/pathfinder*/target. Open or build Commonshell, "
             "or set CS_BIN to the path of cs.")


# ---------- talking to the Commonshell store ----------

class Store:
    def __enter__(self):
        cs = find_cs()
        self.static = tempfile.mkdtemp(prefix="cs-todo-sync-")
        with open(os.path.join(self.static, "index.html"), "w") as f:
            f.write('<html><head><meta name="cs-token" content=""></head></html>')
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        self.port = s.getsockname()[1]
        s.close()
        self.proc = subprocess.Popen(
            [cs, "serve", "--port", str(self.port), "--no-sync", "--static", self.static],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        self.base = f"http://127.0.0.1:{self.port}"
        for _ in range(100):
            try:
                page = urllib.request.urlopen(self.base + "/", timeout=2).read().decode()
                self.token = re.search(r'name="cs-token" content="([^"]+)"', page).group(1)
                return self
            except Exception:
                time.sleep(0.2)
        self.proc.kill()
        sys.exit("todo_sync: couldn't start `cs serve`")

    def __exit__(self, *exc):
        self.proc.terminate()
        try:
            self.proc.wait(5)
        except subprocess.TimeoutExpired:
            self.proc.kill()

    def call(self, name, **args):
        req = urllib.request.Request(
            f"{self.base}/api/{name}", data=json.dumps(args).encode(),
            headers={"content-type": "application/json", "x-cs-token": self.token},
        )
        out = json.loads(urllib.request.urlopen(req, timeout=60).read())
        if isinstance(out, dict) and out.get("ok") is False:
            raise RuntimeError(f"{name}: {out.get('error')}")
        return out["value"]

    def project(self, goal_id):
        for g in self.call("goals", include_done=True, include_archived=True)["goals"]:
            if g["goal"]["id"] == goal_id:
                return g
        sys.exit(f"todo_sync: project {goal_id} not found in Commonshell")


# ---------- todos.md <-> items ----------

def parse(md):
    """-> (preamble lines, [section names], [items]) ; item = dict(section, text, done, id)"""
    preamble, sections, items, section = [], [], [], None
    for line in md.splitlines():
        if line.startswith("## "):
            section = line[3:].strip()
            sections.append(section)
            continue
        m = ITEM.match(line)
        if m and section is not None:
            items.append({"section": section, "text": m.group(2).strip(),
                          "done": m.group(1) != " ", "id": m.group(3)})
        elif section is None:
            preamble.append(line)
    while preamble and not preamble[-1].strip():
        preamble.pop()
    return preamble, sections, items


def title_of(section, text):
    return f"[{section}] {text}"


def split_title(title):
    m = TITLE.match(title)
    return (m.group(1), m.group(2)) if m else (NEW_SECTION, title)


def snapshot(project):
    snap = {}
    for t in project["tasks"]:
        if t["status"] == "cancelled":
            continue
        section, text = split_title(t["title"])
        snap[t["id"]] = {"section": section, "text": text, "done": t["status"] == "done",
                         "position": t["position"]}
    return snap


def render(state, snap):
    order = list(state.get("sections", []))
    for v in sorted(snap.values(), key=lambda v: v["position"]):
        if v["section"] not in order:
            order.append(v["section"])
    out = list(state.get("preamble", [])) + [""]
    for section in order:
        rows = sorted(((i, v) for i, v in snap.items() if v["section"] == section),
                      key=lambda iv: iv[1]["position"])
        if not rows:
            continue
        out.append(f"## {section}")
        for i, v in rows:
            out.append(f"- [{'x' if v['done'] else ' '}] {v['text']} <!-- cs:{i} -->")
        out.append("")
    return "\n".join(out).rstrip() + "\n"


# ---------- commands ----------

def load_state():
    if not os.path.exists(STATE):
        sys.exit("todo_sync: no state.json; run `seed` first")
    with open(STATE) as f:
        return json.load(f)


def save(state, store):
    snap = snapshot(store.project(state["goal_id"]))
    state["snapshot"] = snap
    state["synced_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    with open(STATE + ".tmp", "w") as f:
        json.dump(state, f, indent=1, ensure_ascii=False)
    os.replace(STATE + ".tmp", STATE)
    md = render(state, snap)
    with open(MIRROR, "w") as f:
        f.write(md)
    return md


def seed(path):
    if os.path.exists(STATE):
        sys.exit("todo_sync: already seeded (state.json exists)")
    preamble, sections, items = parse(open(path).read())
    with Store() as s:
        for g in s.call("goals", include_done=True, include_archived=True)["goals"]:
            if g["goal"]["title"] == PROJECT_TITLE:
                sys.exit(f"todo_sync: a project named {PROJECT_TITLE!r} already exists ({g['goal']['id']})")
        goal = s.call("add_goal", text=f"{PROJECT_TITLE}\n{PROJECT_DESC}")["goal"]
        for it in items:
            t = s.call("add_task", goal_id=goal["id"], title=title_of(it["section"], it["text"]))["task"]
            if it["done"]:
                s.call("complete_task", task_id=t["id"], result="pass",
                       notes="Already marked done in Muse's todos.md when the project was created.")
        state = {"goal_id": goal["id"], "preamble": preamble, "sections": sections}
        sys.stdout.write(save(state, s))


def export():
    state = load_state()
    with Store() as s:
        sys.stdout.write(save(state, s))


def do_import(path):
    md = sys.stdin.read() if path == "-" else open(path).read()
    state = load_state()
    preamble, sections, items = parse(md)
    if not items:
        sys.exit("todo_sync: no todo items found in the input; nothing changed")
    last = state.get("snapshot", {})
    kept = {it["id"] for it in items if it["id"] in last}
    if last and "--force" not in sys.argv and len(kept) < len(last) / 2:
        sys.exit(f"todo_sync: refusing import: only {len(kept)} of {len(last)} known items "
                 "(<!-- cs:ID --> comments) are in the input, so it would add duplicates and "
                 "cancel the rest. Keep the id comments from the last export, or pass --force.")
    log = []
    with Store() as s:
        live = {t["id"]: t for t in s.project(state["goal_id"])["tasks"]}
        seen = set()
        for it in items:
            tid = it["id"] if it["id"] in live else None
            if tid is None:
                t = s.call("add_task", goal_id=state["goal_id"], title=title_of(it["section"], it["text"]))["task"]
                log.append(f"added: {it['text'][:70]}")
                if it["done"]:
                    s.call("complete_task", task_id=t["id"], result="pass", notes="Added already done by Muse.")
                continue
            seen.add(tid)
            task, prev = live[tid], last.get(tid)
            cur_section, cur_text = split_title(task["title"])
            # text/section: Muse's edit wins only if Muse changed it since the last sync
            if prev is None or (it["text"], it["section"]) != (prev["text"], prev["section"]):
                if (it["text"], it["section"]) != (cur_text, cur_section):
                    s.call("update_task", task_id=tid, title=title_of(it["section"], it["text"]))
                    log.append(f"renamed: {it['text'][:70]}")
            is_done = task["status"] == "done"
            if it["done"] and not is_done and task["status"] != "cancelled":
                s.call("complete_task", task_id=tid, result="pass", notes="Checked off by Muse in todos.md.")
                log.append(f"done (Muse): {it['text'][:70]}")
            elif not it["done"] and is_done and prev is not None and prev["done"]:
                s.call("set_status", task_id=tid, status="todo")
                log.append(f"reopened (Muse): {it['text'][:70]}")
        for tid, prev in last.items():
            if tid not in seen and tid in live and live[tid]["status"] not in ("cancelled",):
                s.call("set_status", task_id=tid, status="cancelled")
                log.append(f"cancelled (removed by Muse): {prev['text'][:70]}")
        state["preamble"] = preamble
        state["sections"] = sections
        out = save(state, s)
    sys.stderr.write("\n".join(log or ["no changes from Muse"]) + "\n")
    sys.stdout.write(out)


def main():
    if len(sys.argv) < 2 or sys.argv[1] not in ("export", "import", "seed"):
        sys.exit(__doc__)
    with open(os.path.join(HERE, ".lock"), "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        cmd = sys.argv[1]
        if cmd == "export":
            export()
        elif len(sys.argv) < 3:
            sys.exit(f"todo_sync: {cmd} needs a file (or - for stdin)")
        elif cmd == "seed":
            seed(sys.argv[2])
        else:
            do_import(sys.argv[2])


if __name__ == "__main__":
    main()
