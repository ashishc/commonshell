import { Clock, GitBranch, Sparkles, Terminal } from "lucide-react";
import { useEffect, useState } from "react";
import { prettyPath } from "../format";
import { CUSTOM_AGENT_CLIS, sessions, type CustomAgent, type EngineInfo, type SessionInfo } from "../sessions";
import { Field, Sheet, phoneInput } from "./PhoneUi";

// The desktop's New ▾ menu on the phone: a folder on the Mac, then how to
// start there (a Commonshell agent, its own worktree, another coding agent),
// or a scheduled session. An empty folder means Settings → Default folder.

export type NewKind = { kind: "agent" | "worktree" } | { kind: "engine"; engine: string } | { kind: "custom"; agent: string };

export function PhoneNewSession(props: {
  open: SessionInfo[];
  onStart: (how: NewKind, cwd: string | undefined) => void;
  onSchedule: () => void;
  onClose: () => void;
}): React.JSX.Element {
  const [cwd, setCwd] = useState("");
  const [folders, setFolders] = useState<string[]>(() => unique(props.open.map((s) => s.cwd)));
  const [engines, setEngines] = useState<EngineInfo[] | null>(null);
  // The custom agents made in the Mac's New menu (Settings).
  const [custom, setCustom] = useState<CustomAgent[]>([]);

  useEffect(() => {
    sessions
      .engines()
      .then(setEngines)
      .catch(() => setEngines([]));
    sessions
      .list()
      .then((r) => setCustom(r.settings.custom_agents ?? []))
      .catch(() => {});
    sessions
      .history()
      .then((h) => setFolders((f) => unique([...f, ...h.map((e) => e.cwd)])))
      .catch(() => {});
  }, []);

  const start = (how: NewKind) => props.onStart(how, cwd.trim() || undefined);
  const agyInstalled = engines?.some((e) => e.id === "antigravity" && e.installed) ?? false;
  const others = (engines ?? []).filter((e) => !(agyInstalled && e.id === "antigravity"));

  return (
    <Sheet title="New session" onClose={props.onClose}>
      <div data-testid="phone-new-session" className="flex flex-col gap-5">
        <Field label="Folder on your Mac" hint="Empty starts in Settings → Default folder.">
          <input
            data-testid="phone-new-cwd"
            list="phone-new-folders"
            value={cwd}
            onChange={(e) => setCwd(e.target.value)}
            placeholder="Default folder"
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
            className={`${phoneInput} font-mono`}
          />
          <datalist id="phone-new-folders">
            {folders.map((f) => (
              <option key={f} value={f} />
            ))}
          </datalist>
        </Field>
        {folders.length > 0 && (
          <div className="-mt-2 flex flex-wrap gap-2">
            {folders.slice(0, 6).map((f) => (
              <button
                key={f}
                type="button"
                onClick={() => setCwd(f)}
                className={`max-w-full truncate rounded-full border px-3 py-1.5 font-mono text-[length:calc(12px*var(--cs-text,1))] ${
                  cwd === f ? "border-fg text-fg" : "border-line text-dim"
                }`}
              >
                {prettyPath(f)}
              </button>
            ))}
          </div>
        )}

        <div className="flex flex-col">
          <Choice testid="phone-new-agent" icon={<Sparkles size={18} className="text-accent-ink" />} title="Commonshell agent" detail="Claude that remembers this project" onClick={() => start({ kind: "agent" })} />
          {agyInstalled && (
            <Choice testid="phone-new-engine-antigravity" icon={<Sparkles size={18} className="text-accent-ink" />} title="Commonshell agent · Antigravity" detail="Antigravity that remembers this project" onClick={() => start({ kind: "engine", engine: "antigravity" })} />
          )}
          <Choice
            testid="phone-new-worktree"
            icon={<GitBranch size={18} />}
            title="In its own worktree"
            detail="Its own branch and folder, so agents on one repo don't collide"
            onClick={() => start({ kind: "worktree" })}
          />
          <Choice testid="phone-new-schedule" icon={<Clock size={18} />} title="Scheduled session…" detail="Run later, or on a repeat" onClick={props.onSchedule} />
        </div>

        {custom.length > 0 && (
          <div data-testid="phone-new-custom" className="flex flex-col gap-1">
            <h3 className="px-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">Custom agents</h3>
            {custom.map((a) => (
              <Choice
                key={a.id}
                testid={`phone-new-custom-${a.id}`}
                icon={<Sparkles size={18} />}
                title={a.name}
                detail={CUSTOM_AGENT_CLIS.find((c) => c.id === a.cli)?.label ?? a.cli}
                onClick={() => start({ kind: "custom", agent: a.id })}
              />
            ))}
          </div>
        )}

        <div className="flex flex-col gap-1">
          <h3 className="px-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">Other agents</h3>
          {engines === null && <p className="px-1 py-2 text-[length:calc(13px*var(--cs-text,1))] text-dim">Looking…</p>}
          {engines !== null && others.length === 0 && <p className="px-1 py-2 text-[length:calc(13px*var(--cs-text,1))] text-dim">None set up on your Mac.</p>}
          {others.map((e) => (
            <Choice
              key={e.id}
              testid={`phone-new-engine-${e.id}`}
              icon={<Terminal size={18} />}
              title={e.label}
              detail={e.installed ? undefined : "Not installed on your Mac"}
              disabled={!e.installed}
              onClick={() => start({ kind: "engine", engine: e.id })}
            />
          ))}
        </div>
      </div>
    </Sheet>
  );
}

function Choice(props: { testid: string; icon: React.ReactNode; title: string; detail?: string; disabled?: boolean; onClick: () => void }): React.JSX.Element {
  return (
    <button
      type="button"
      data-testid={props.testid}
      disabled={props.disabled}
      onClick={props.onClick}
      className="flex items-center gap-3 rounded-xl px-2 py-3 text-left active:bg-raised disabled:opacity-50"
    >
      <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-raised text-fg">{props.icon}</span>
      <span className="min-w-0">
        <span className="block text-[length:calc(15px*var(--cs-text,1))] font-medium">{props.title}</span>
        {props.detail && <span className="block text-[length:calc(12.5px*var(--cs-text,1))] leading-snug text-subtle">{props.detail}</span>}
      </span>
    </button>
  );
}

function unique(xs: string[]): string[] {
  return [...new Set(xs.filter(Boolean))];
}
