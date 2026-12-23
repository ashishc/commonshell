import { PluginView } from "../../src/components/PluginView";
import { onShowPlugin } from "../../src/plugins";
import { createRoot } from "react-dom/client";
import "../../src/index.css";
import { KnowledgePanel } from "../../src/components/KnowledgePanel";
import { DashboardStrip } from "../../src/components/DashboardStrip";
import { PhoneMemory } from "../../src/components/PhoneMemory";
import { SavingsChip } from "../../src/components/SavingsChip";
import { PhoneTeam } from "../../src/components/PhoneTeam";
import { ProjectsPanel } from "../../src/components/ProjectsPanel";
import { SettingsPanel } from "../../src/components/SettingsPanel";
import { SessionsPanel } from "../../src/components/SessionsPanel";
import { PhoneApp } from "../../src/components/PhoneApp";
import { ScheduleDialog } from "../../src/components/ScheduleDialog";
import { TitleBar } from "../../src/components/TitleBar";
import { newKind } from "../../src/newDefault";
import { SessionsSidebar, useSidebar } from "../../src/components/SessionsSidebar";
import { useState } from "react";
import type { SessionInfo } from "../../src/sessions";

function SidebarHarness(): React.JSX.Element {
  const now = Date.now();
  const [list, setList] = useState<SessionInfo[]>(
    () =>
      [
        { id: "a", title: "Orders API", cwd: "/Users/me/code/orders", status: "busy", mode: "terminal", shell: false, agent: true, engine: null, created_at: now, updated_at: now },
        { id: "b", title: "Docs site", cwd: "/Users/me/code/docs", status: "ready", mode: "chat", shell: false, agent: false, engine: "kiro", created_at: now, updated_at: now },
        { id: "c", title: "Fix login", cwd: "/Users/me/code/app-wt", status: "waiting", mode: "terminal", shell: false, agent: true, engine: null, worktree: { repo: "/Users/me/code/app", path: "/Users/me/code/app-wt", branch: "cs/fix-login" }, created_at: now, updated_at: now },
        { id: "d", title: "zsh", cwd: "/Users/me", status: "ready", mode: "terminal", shell: true, agent: false, engine: null, created_at: now, updated_at: now },
      ] as unknown as SessionInfo[],
  );
  const [activeId, setActiveId] = useState("a");
  const { sidebar, setWidth, toggle } = useSidebar();
  const log: string[] = ((window as unknown as { __sidebar?: string[] }).__sidebar ??= []);
  const noop = () => {};
  return (
    <div className="flex h-full flex-col bg-canvas text-fg">
      <TitleBar
        sessions={list}
        done={new Set(["b"])}
        activeId={activeId}
        view="session"
        onSelect={(id) => setActiveId(id)}
        onNew={noop}
        onAgent={noop}
        onEngine={noop}
        onShell={noop}
        onClose={(id) => setList((l) => l.filter((s) => s.id !== id))}
        onRename={(id, title) => setList((l) => l.map((s) => (s.id === id ? { ...s, title } : s)))}
        onView={noop}
        onPhone={noop}
        onMemory={noop}
        onWorktree={noop}
        onTeam={noop}
        microbrowserOpen={false}
        onMicrobrowser={noop}
        filesOpen={false}
        onFiles={noop}
        sidebarOpen={sidebar.open}
        onSidebar={toggle}
      />
      <div className="flex min-h-0 flex-1">
        {sidebar.open && (
          <SessionsSidebar
            sessions={list}
            done={new Set(["b"])}
            activeId={activeId}
            showingSession
            width={sidebar.width}
            onWidth={setWidth}
            onHide={toggle}
            onSelect={(id) => (log.push(`select:${id}`), setActiveId(id))}
            onClose={(id) => (log.push(`close:${id}`), setList((l) => l.filter((s) => s.id !== id)))}
            onRename={(id, title) => (log.push(`rename:${id}:${title}`), setList((l) => l.map((s) => (s.id === id ? { ...s, title } : s))))}
            onReopen={(id) => log.push(`reopen:${id}`)}
          />
        )}
        <main data-testid="harness-main" className="flex min-w-0 flex-1 items-center justify-center bg-surface text-subtle">
          Session {list.find((s) => s.id === activeId)?.title ?? "none"}
        </main>
      </div>
    </div>
  );
}

const params = new URLSearchParams(location.search);
if (params.get("theme") === "dark" || params.get("theme") === "light") document.documentElement.dataset.theme = params.get("theme")!;
const root = createRoot(document.getElementById("root")!);

if (params.get("show") === "projects") {
  root.render(<ProjectsPanel />);
} else if (params.get("show") === "settings") {
  const settings = { theme: "system", claude_path: "", mode: "terminal", permission_mode: "", model: "", phone_web_url: "", keep_awake: false, open_at_login: false, permissions: false, default_cwd: "" } as unknown as import("../../src/sessions").Settings;
  if (params.get("agent")) Object.assign(settings, { agent: params.get("agent"), app_url: "http://localhost:3000", app_start: "npm run dev" });
  const initialTab = (params.get("tab") ?? undefined) as Parameters<typeof SettingsPanel>[0]["initialTab"];
  root.render(<SettingsPanel settings={settings} initialTab={initialTab} onSave={async () => {}} onPatch={() => {}} onClose={() => {}} />);
} else if (params.get("show") === "sessions") {
  root.render(<SessionsPanel onSelect={() => {}} onReopen={() => {}} onCloseSession={() => {}} onNew={() => {}} onClose={() => {}} />);
} else if (params.get("show") === "schedule") {
  root.render(<ScheduleDialog cwd="/Users/me/code/orders" onClose={() => {}} />);
  if (params.get("tab") === "settings") {
    setTimeout(() => (document.querySelector('[data-testid="schedule-tab-settings"]') as HTMLButtonElement | null)?.click(), 400);
  }
} else if (params.get("show") === "titlebar") {
  // The desktop title bar with sample sessions (test-only data).
  const now = Date.now();
  let sessions = [
    { id: "a", title: "Orders API", cwd: "/Users/me/code/orders", status: "busy", mode: "terminal", shell: false, agent: true, engine: null, created_at: now, updated_at: now },
    { id: "b", title: "Docs site", cwd: "/Users/me/code/docs", status: "ready", mode: "terminal", shell: false, agent: false, engine: null, created_at: now, updated_at: now },
    { id: "c", title: "zsh", cwd: "/Users/me", status: "exited", mode: "terminal", shell: true, agent: false, engine: null, created_at: now, updated_at: now },
  ] as unknown as import("../../src/sessions").SessionInfo[];
  // ?tabs=N: more sample tabs, enough to overflow the tab strip.
  for (let i = sessions.length; i < Number(params.get("tabs") ?? 0); i++)
    sessions.push({ ...sessions[1], id: `t${i}`, title: `Tab ${i + 1}` });
  let activeId = sessions[Number(params.get("active") ?? 0)]?.id ?? "a";
  let customCommands: import("../../src/sessions").CustomCommand[] = [];
  (window as unknown as { __customCommands: import("../../src/sessions").CustomCommand[] }).__customCommands = customCommands;
  const noop = () => {};
  // What the toolbar and Tools menu opened, for the tests to read.
  const opened: string[] = ((window as unknown as { __opened: string[] }).__opened = []);
  const rec = (what: string) => () => opened.push(what);
  document.getElementById("root")!.style.cssText = "max-width:none;padding:0;margin:0;width:100%";
  // Settings → Default agent, as the title bar's stars set it (test-only).
  let defaultAgent: string | null = null;
  // Settings → custom agents, as the New menu saves them (test-only).
  let customAgents: import("../../src/sessions").CustomAgent[] = [
    { id: "rev", name: "Reviewer", cli: "claude", prompt: "Review-only: never edit files." },
  ];
  (window as unknown as { __customAgents: unknown }).__customAgents = customAgents;
  (window as unknown as { __defaultAgent: string | null }).__defaultAgent = null;
  const launchCommand = (id: string) => {
    opened.push(`new:command:${id}`);
    const cmd = customCommands.find((c) => c.id === id);
    const cwd = cmd?.cwd || "/Users/me/code/pathfinder";
    const folder = cwd.replace(/\/+$/, "").split("/").pop() || cwd;
    const sid = `cmd-${sessions.length}`;
    sessions = [
      ...sessions,
      { id: sid, title: folder, cwd, status: "ready", mode: "terminal", shell: false, agent: false, custom_command: id } as unknown as import("../../src/sessions").SessionInfo,
    ];
    activeId = sid;
    render();
  };
  const render = () => root.render(
    <div className="w-full overflow-hidden rounded-lg border border-line bg-canvas">
      <TitleBar
        sessions={sessions}
        done={new Set()}
        activeId={activeId}
        view="session"
        onSelect={(id) => {
          activeId = id;
          render();
        }}
        onNew={() => {
          // What App's create() starts for New: the kind picked in the New menu.
          const k = newKind();
          if (k.kind === "command" && k.command) launchCommand(k.command);
          else opened.push(`new:${k.engine ?? k.kind}`);
        }}
        onAgent={rec("new:agent")}
        onEngine={(id) => opened.push(`new:${id}`)}
        onClaudeAgent={(a) => opened.push(`new:agent:${a}`)}
        defaultAgent={defaultAgent}
        onDefaultAgent={(a) => {
          (window as unknown as { __defaultAgent: string | null }).__defaultAgent = a;
          defaultAgent = a;
          render();
        }}
        customAgents={customAgents}
        onCustomAgent={(id) => opened.push(`new:custom:${id}`)}
        onCustomAgents={(list) => {
          (window as unknown as { __customAgents: unknown }).__customAgents = list;
          customAgents = list;
          render();
        }}
        onShell={rec("new:shell")}
        customCommands={customCommands}
        onCommand={launchCommand}
        onSaveCustomCommands={(next) => {
          customCommands = next;
          (window as unknown as { __customCommands: import("../../src/sessions").CustomCommand[] }).__customCommands = next;
          render();
        }}
        onClose={(id) => {
          sessions = sessions.filter((s) => s.id !== id);
          if (activeId === id) activeId = sessions[0]?.id ?? "";
          render();
        }}
        onRename={noop}
        onView={(v) => opened.push(v)}
        microbrowserOpen={false}
        onMemory={rec("memory")}
        onWorktree={noop}
        onTeam={rec("team")}
        onPhone={rec("phone")}
        browserBusy={new URLSearchParams(location.search).has("busy")}
        browserOpen={new URLSearchParams(location.search).has("browserOpen")}
        onMicrobrowser={rec("browser")}
        filesOpen={false}
        onFiles={rec("files")}
      />
      {pluginId && (
        <div className="relative h-[520px] border-t border-line">
          <PluginView
            id={pluginId}
            visible
            onClose={() => {
              pluginId = null;
              render();
            }}
          />
        </div>
      )}
    </div>,
  );
  // As App does: a plugin opened from Tools shows as a view below the title bar.
  let pluginId: string | null = null;
  onShowPlugin((id) => {
    opened.push(`show:${id}`);
    pluginId = id;
    render();
  });
  render();
  if (params.get("tabmenu") === "1") {
    setTimeout(() => {
      const tab = document.querySelector('[data-testid="session-tab-0"]') as HTMLElement | null;
      tab?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 330, clientY: 30 }));
    }, 800);
  }
  if (params.get("tools") === "1") {
    setTimeout(() => (document.querySelector('[data-testid="tools-menu"]') as HTMLButtonElement | null)?.click(), 800);
  }
  if (params.get("menu") === "1") {
    setTimeout(() => (document.querySelector('[data-testid="agent-menu"]') as HTMLButtonElement | null)?.click(), 800);
  }
} else if (params.get("show") === "sidebar") {
  // The desktop window's title bar and left sessions sidebar, with sample
  // sessions (test-only data). What was clicked is recorded in window.__sidebar.
  document.getElementById("root")!.style.cssText = "max-width:none;padding:0;margin:0;width:100%;height:100vh";
  root.render(<SidebarHarness />);
} else if (params.get("show") === "chip") {
  // The counter as it sits in the desktop tab bar and the phone's session list header.
  root.render(
    <div className="flex flex-col gap-6">
      <div className="flex h-10 items-center gap-2 rounded-lg border border-line bg-canvas px-3"><SavingsChip /></div>
      <div className="flex h-12 items-center justify-between gap-2 rounded-2xl border border-line bg-surface px-4">
        <h2 className="text-[17px] font-semibold">Sessions</h2>
        <SavingsChip />
      </div>
    </div>,
  );
} else if (params.get("show") === "dashboard") {
  root.render(<DashboardStrip />);
} else if (params.get("show") === "phoneapp") {
  // The whole phone app, with a paired Mac and two sessions (test-only data).
  // ?tab= and ?view= pick the screen it opens on.
  if (params.get("tab")) localStorage.setItem("cs.phone.tab", params.get("tab")!);
  if (params.get("view")) localStorage.setItem("cs.phone.view", params.get("view")!);
  if (params.get("ptheme")) localStorage.setItem("cs.phone.theme", params.get("ptheme")!);
  if (params.get("ptext")) localStorage.setItem("cs.phone.textScale", params.get("ptext")!);
  if (params.get("sheet") === "sessions") {
    setTimeout(() => (document.querySelector('[aria-label="Choose a session"]') as HTMLButtonElement | null)?.click(), 1500);
    if (params.get("which") === "history") {
      setTimeout(() => (document.querySelector('[data-testid="sessions-tab-history"]') as HTMLButtonElement | null)?.click(), 2200);
    }
  }
  if (params.get("sheet") === "schedule") {
    setTimeout(() => (document.querySelector('[data-testid="schedule-new"]') as HTMLButtonElement | null)?.click(), 1800);
  }
  const width = Number(params.get("width") ?? 390);
  // Headless Chrome won't go under 500px wide, so the phone is a `width` column. The
  // transform makes that column the box for fixed elements (sheets, overlays), as the
  // phone's screen is, instead of the wider window.
  document.getElementById("root")!.style.cssText = `width:${width}px;max-width:none;padding:0;margin:0;height:100vh;transform:translateZ(0)`;
  root.render(
    <PhoneApp
      macs={[{ id: "m1", name: "Sam's MacBook" }]}
      mac={{ id: "m1", name: "Sam's MacBook" }}
      onSwitchMac={() => {}}
      onPairAnother={() => {}}
      onPairAgain={() => {}}
    />,
  );
  if (params.get("sheet") === "1") {
    setTimeout(() => (document.querySelector('[aria-label="Choose a session"]') as HTMLButtonElement | null)?.click(), 1500);
  }
} else if (params.get("show") === "phoneteam") {
  const width = Number(params.get("width") ?? 390);
  document.getElementById("root")!.style.width = `${width}px`;
  root.render(<PhoneTeam />);
} else if (params.get("show") === "phone") {
  // Headless Chrome won't go under 500px wide, so a phone column is set here (under every breakpoint from sm up).
  const width = Number(params.get("width") ?? 390);
  document.getElementById("root")!.style.width = `${width}px`;
  root.render(<PhoneMemory />);
  if (params.get("view") === "usage") {
    setTimeout(() => (document.querySelector('[data-testid="knowledge-view-usage"]') as HTMLButtonElement | null)?.click(), 50);
  }
  // Debug aid: list the widest elements, so a layout that overflows the phone shows which one.
  if (params.get("debug") === "1") {
    setTimeout(() => {
      const wide = [...document.querySelectorAll<HTMLElement>("#root *")]
        .map((el) => ({ el, w: el.getBoundingClientRect().width, tag: el.tagName.toLowerCase(), cls: (el.className?.baseVal ?? el.className ?? "").toString().slice(0, 80), tid: el.dataset.testid ?? "" }))
        .filter((x) => x.w > window.innerWidth)
        .sort((a, b) => b.w - a.w)
        .slice(0, 12);
      const pre = document.createElement("pre");
      pre.id = "debug-wide";
      pre.textContent = `viewport ${window.innerWidth}\n` + wide.map((x) => `${x.w.toFixed(0)} ${x.tag} [${x.tid}] ${x.cls}`).join("\n");
      document.body.prepend(pre);
    }, 2500);
  }
} else {
  root.render(<KnowledgePanel />);
  if (params.get("view") === "usage") {
    // Open Token use once the panel has rendered.
    setTimeout(() => (document.querySelector('[data-testid="knowledge-view-usage"]') as HTMLButtonElement | null)?.click(), 50);
  }
}
