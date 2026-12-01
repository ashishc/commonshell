import { ChevronLeft, FileText, MoreHorizontal } from "lucide-react";
import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { dropDraft, getDraft, setDraft } from "../fileDrafts";
import { keys } from "../format";
import { sessions, type FileView } from "../sessions";
import type { Jump } from "./FileEditor";

// The editor (CodeMirror) is large; it loads when a file is first opened for editing.
const FileEditor = lazy(() => import("./FileEditor").then((m) => ({ default: m.FileEditor })));
import { Markdown } from "./Markdown";

// One file: edit it (code editor with find and replace), see it (Markdown
// rendered, images shown), and its git diff. Unsaved edits are kept as a
// draft until saved or thrown away; a save is refused if the file changed on
// disk meanwhile (Claude may be editing it too) and the person picks what
// wins. While open, the file is checked for changes every few seconds.

type Tab = "edit" | "preview" | "diff";

/** How often the open file is checked for changes on disk. */
const CHECK_EVERY = 4000;

/** The tab picked last, used again for the next file that has it. */
let lastTab: Tab | null = null;

function splitPath(display: string): { name: string; dir: string } {
  const i = display.lastIndexOf("/");
  return i < 0 ? { name: display, dir: "" } : { name: display.slice(i + 1), dir: display.slice(0, i) };
}

export function formatSize(bytes: number): string {
  return bytes < 1024 * 1024 ? `${Math.ceil(bytes / 1024)} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/** Why a save didn't happen, or the file changed under the editor. */
type Conflict = "changed" | "deleted" | "exists" | "stale-draft" | null;

export function FileDetail(props: {
  sessionId: string;
  path: string;
  jump: Jump | null;
  phone: boolean;
  /** Narrow layouts show a back button to the list. */
  onBack?: () => void;
  /** Bumped when files may have changed (Claude finished a tool call, someone saved). */
  tick: number;
  /** The file's actions (rename, delete, …) for the "…" menu, at a point. */
  onMenu: (path: string, at: { x: number; y: number }) => void;
  onStatus: (message: string) => void;
}): React.JSX.Element {
  const { phone, path, sessionId } = props;
  const [view, setView] = useState<FileView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab | null>(null);
  /** The editor's text now, the text on disk it started from, and that version. */
  const [text, setText] = useState("");
  const [saved, setSaved] = useState("");
  /** The editor's text right now (edits can arrive while a save is on its way). */
  const textNow = useRef("");
  const base = useRef<string | null>(null);
  const [conflict, setConflict] = useState<Conflict>(null);
  const [busy, setBusy] = useState(false);
  /** A new editor (fresh text): a different file, a reload. */
  const [generation, setGeneration] = useState(0);
  const dirty = text !== saved;
  const state = useRef({ dirty, busy });
  state.current = { dirty, busy };
  /** The version on disk last seen, and one the person chose to keep editing over. */
  const seen = useRef<string | null>(null);
  /** Checks wait until the file has loaded once. */
  const loaded = useRef(false);
  const kept = useRef<string | null | undefined>(undefined);
  const onStatus = useRef(props.onStatus);
  onStatus.current = props.onStatus;

  const textual = view?.content.kind === "text" || view?.content.kind === "markdown";

  /** Load the file; a draft of unsaved edits comes back with it. */
  const load = useCallback(
    async (quiet = false) => {
      try {
        const v = await sessions.fileView(sessionId, path);
        const disk = v.content.kind === "text" || v.content.kind === "markdown" ? v.content.text : "";
        const draft = getDraft(path);
        setView(v);
        setError(null);
        setSaved(disk);
        seen.current = v.version ?? null;
        loaded.current = true;
        if (draft && draft.text !== disk) {
          setText(draft.text);
          textNow.current = draft.text;
          base.current = draft.base;
          setConflict(draft.base !== (v.version ?? null) ? "stale-draft" : null);
        } else {
          if (draft) dropDraft(path);
          setText(disk);
          textNow.current = disk;
          base.current = v.version ?? null;
          setConflict(null);
        }
        setGeneration((g) => g + 1);
        const tabs = tabsOf(v);
        setTab((cur) => {
          if (quiet && cur && tabs.includes(cur)) return cur;
          if (props.jump && tabs.includes("edit")) return "edit";
          if (lastTab && tabs.includes(lastTab)) return lastTab;
          return v.diff && !draft ? "diff" : tabs[0];
        });
      } catch (e) {
        setError(String(e));
      }
    },
    // A jump to a line opens the editor tab; it doesn't reload the file.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [sessionId, path],
  );

  useEffect(() => {
    setView(null);
    setTab(null);
    void load();
  }, [load]);

  // A search result in this file: show the editor at it.
  useEffect(() => {
    if (props.jump && view && tabsOf(view).includes("edit")) setTab("edit");
  }, [props.jump, view]);

  /** Has the file changed on disk? Unedited, it just reloads; edited, the person decides. */
  const check = useCallback(async () => {
    if (!loaded.current || state.current.busy || document.visibilityState === "hidden") return;
    let now: string | null;
    try {
      now = await sessions.fileVersion(sessionId, path);
    } catch {
      return; // offline for a moment: try again later
    }
    seen.current = now;
    if (now === base.current || now === kept.current) return;
    if (!state.current.dirty) {
      await load(true);
      if (now) onStatus.current("Updated: the file changed on disk.");
    } else {
      setConflict(now === null ? "deleted" : "changed");
    }
  }, [sessionId, path, load]);

  useEffect(() => {
    const timer = setInterval(() => void check(), CHECK_EVERY);
    return () => clearInterval(timer);
  }, [check]);
  useEffect(() => {
    if (props.tick) void check();
    // Only a new tick checks.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.tick]);

  const edit = (next: string) => {
    setText(next);
    textNow.current = next;
    if (next === saved && conflict !== "stale-draft") dropDraft(path);
    else setDraft(path, { text: next, base: base.current, at: Date.now() });
  };

  const save = async (force = false) => {
    if (!view || view.readonly || busy) return;
    setBusy(true);
    try {
      const sent = text;
      const r = await sessions.fileSave(sessionId, path, sent, base.current, force);
      if (r.saved) {
        base.current = r.version;
        setSaved(sent);
        setConflict(null);
        // Typed while saving: still a draft, now over the saved version.
        if (textNow.current === sent) dropDraft(path);
        else setDraft(path, { text: textNow.current, base: r.version, at: Date.now() });
        kept.current = undefined;
        props.onStatus(`Saved ${splitPath(view.display).name}.`);
        // The diff changed; the text in the editor stays as it is.
        void sessions.fileView(sessionId, path).then((v) => setView(v), () => {});
      } else {
        setConflict(r.conflict);
      }
    } catch (e) {
      props.onStatus(`Couldn't save: ${String(e)}. Your changes are kept.`);
    } finally {
      setBusy(false);
    }
  };

  /** Throw the edits away and show the file as it is on disk. */
  const discard = async () => {
    dropDraft(path);
    setConflict(null);
    await load(true);
  };

  const shown = splitPath(view?.display ?? path);
  const tabs = view ? tabsOf(view) : [];
  const readonly = view?.readonly ?? null;

  return (
    <div data-testid="file-detail" className="flex h-full min-h-0 flex-col bg-surface">
      <div className={`flex shrink-0 items-center gap-1.5 border-b border-line px-2 ${phone ? "h-14" : "h-11"}`}>
        {props.onBack && (
          <button
            type="button"
            aria-label="Back to files"
            data-testid="file-back"
            onClick={props.onBack}
            className={`grid place-items-center rounded-md text-dim hover:bg-raised hover:text-fg active:bg-raised ${phone ? "size-10" : "size-7"}`}
          >
            <ChevronLeft size={phone ? 22 : 17} strokeWidth={1.9} />
          </button>
        )}
        <span className={`min-w-0 flex-1 ${props.onBack ? "" : "pl-1.5"}`} title={view?.path ?? path}>
          <span className={`flex items-center gap-1.5 font-semibold ${phone ? "text-[length:calc(15.5px*var(--cs-text,1))]" : "text-[length:calc(13px*var(--cs-text,1))]"}`}>
            <span className="truncate">{shown.name}</span>
            {dirty && <span data-testid="file-dirty" aria-label="Unsaved changes" className="size-2 shrink-0 rounded-full bg-accent" />}
          </span>
          {shown.dir && <span className={`block truncate text-subtle ${phone ? "text-[length:calc(12.5px*var(--cs-text,1))]" : "text-[length:calc(11px*var(--cs-text,1))]"}`}>{shown.dir}</span>}
        </span>
        {textual && !readonly && (
          <button
            type="button"
            data-testid="file-save"
            disabled={!dirty || busy}
            onClick={() => void save()}
            title={phone ? undefined : `Save (${keys("⌘S")})`}
            className={`rounded-lg bg-ink font-medium text-ink-fg hover:opacity-90 disabled:bg-raised disabled:text-subtle ${
              phone ? "px-4 py-2 text-[length:calc(15px*var(--cs-text,1))]" : "px-2.5 py-1 text-[length:calc(12.5px*var(--cs-text,1))]"
            }`}
          >
            {busy ? "Saving…" : "Save"}
          </button>
        )}
        <button
          type="button"
          aria-label="File actions"
          data-testid="file-actions"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            props.onMenu(view?.path ?? path, { x: r.right - 180, y: r.bottom + 4 });
          }}
          className={`grid place-items-center rounded-md text-dim hover:bg-raised hover:text-fg active:bg-raised ${phone ? "size-10" : "size-7"}`}
        >
          <MoreHorizontal size={phone ? 20 : 16} strokeWidth={1.8} />
        </button>
      </div>

      {view && tabs.length > 1 && (
        <div role="tablist" className={phone ? "flex shrink-0 gap-1 border-b border-line bg-canvas p-2" : "flex shrink-0 gap-1 border-b border-line px-2 py-1.5"}>
          {tabs.map((id) => (
            <button
              key={id}
              type="button"
              role="tab"
              data-testid={`file-tab-${id}`}
              aria-selected={tab === id}
              onClick={() => {
                lastTab = id;
                setTab(id);
              }}
              className={`font-medium ${phone ? "flex-1 rounded-lg py-2.5 text-[length:calc(15px*var(--cs-text,1))]" : "rounded-md px-2.5 py-1 text-[length:calc(12.5px*var(--cs-text,1))]"} ${
                tab === id ? (phone ? "bg-surface text-fg shadow-card" : "bg-raised text-fg") : "text-dim hover:text-fg"
              }`}
            >
              {id === "edit" ? (readonly ? "Text" : "Edit") : id === "diff" ? "Diff" : textual ? "Preview" : "File"}
            </button>
          ))}
        </div>
      )}

      {conflict && (
        <ConflictBar
          conflict={conflict}
          phone={phone}
          onOverwrite={() => void save(true)}
          onDiscard={() => void discard()}
          onKeep={() => {
            // Saving will still ask; meanwhile this change isn't reported again.
            kept.current = seen.current;
            setConflict(null);
          }}
        />
      )}
      {readonly && tab === "edit" && (
        <p data-testid="file-readonly" className={`shrink-0 border-b border-line bg-canvas px-4 py-1.5 text-subtle ${phone ? "text-[length:calc(13.5px*var(--cs-text,1))]" : "text-[length:calc(12px*var(--cs-text,1))]"}`}>
          {readonly}
        </p>
      )}

      <div className={`min-h-0 flex-1 ${tab === "edit" ? "overflow-hidden" : "overflow-auto"}`}>
        {!view && !error && <p className="px-4 py-6 text-center text-[length:calc(13px*var(--cs-text,1))] text-subtle">Loading…</p>}
        {error && <p className="px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] text-danger">{error}</p>}
        {view && tab === "edit" && textual && (
          <Suspense fallback={<p className="px-4 py-6 text-center text-[length:calc(13px*var(--cs-text,1))] text-subtle">Loading…</p>}>
          <FileEditor
            key={`${path}#${generation}`}
            text={text}
            name={shown.name}
            readOnly={!!readonly}
            phone={phone}
            jump={props.jump}
            onChange={edit}
            onSave={() => void save()}
          />
          </Suspense>
        )}
        {view && tab === "preview" && <Rendered view={view} text={textual ? text : null} phone={phone} />}
        {view && tab === "diff" && view.diff && <DiffView diff={view.diff} phone={phone} />}
      </div>
    </div>
  );
}

function tabsOf(v: FileView): Tab[] {
  const k = v.content.kind;
  return [
    ...(k === "text" || k === "markdown" ? (["edit"] as Tab[]) : []),
    ...(k !== "text" ? (["preview"] as Tab[]) : []),
    ...(v.diff ? (["diff"] as Tab[]) : []),
  ];
}

function ConflictBar(props: {
  conflict: NonNullable<Conflict>;
  phone: boolean;
  onOverwrite: () => void;
  onDiscard: () => void;
  onKeep: () => void;
}): React.JSX.Element {
  const { conflict, phone } = props;
  const message =
    conflict === "deleted"
      ? "This file was deleted on disk. Saving puts it back."
      : conflict === "exists"
        ? "A file with this name was created meanwhile."
        : conflict === "stale-draft"
          ? "You have unsaved edits from before, and the file has changed on disk since."
          : "The file changed on disk while you were editing (Claude may have edited it).";
  const button = `rounded-md font-medium ${phone ? "px-3 py-2 text-[length:calc(14px*var(--cs-text,1))]" : "px-2 py-0.5 text-[length:calc(12px*var(--cs-text,1))]"}`;
  return (
    <div data-testid="file-conflict" data-conflict={conflict} className={`shrink-0 border-b border-line bg-warn-soft px-3 py-2 text-fg ${phone ? "text-[length:calc(14px*var(--cs-text,1))]" : "text-[length:calc(12.5px*var(--cs-text,1))]"}`}>
      <p>{message}</p>
      <div className="mt-1.5 flex flex-wrap gap-1.5">
        <button type="button" data-testid="conflict-overwrite" onClick={props.onOverwrite} className={`${button} bg-ink text-ink-fg`}>
          {conflict === "deleted" ? "Save anyway" : "Save mine over it"}
        </button>
        <button type="button" data-testid="conflict-discard" onClick={props.onDiscard} className={`${button} border border-line-strong bg-surface`}>
          {conflict === "deleted" ? "Discard my edits" : "Use the file on disk"}
        </button>
        <button type="button" data-testid="conflict-keep" onClick={props.onKeep} className={`${button} text-dim hover:text-fg`}>
          Keep editing
        </button>
      </div>
    </div>
  );
}

function Truncated(): React.JSX.Element {
  return <p className="border-t border-line px-4 py-2 text-[length:calc(12px*var(--cs-text,1))] text-subtle">Cut short: the rest is on your Mac.</p>;
}

function Rendered({ view, text, phone }: { view: FileView; text: string | null; phone: boolean }): React.JSX.Element {
  const c = view.content;
  switch (c.kind) {
    case "markdown":
      return (
        <div data-testid="file-markdown" className={`px-5 py-4 text-fg ${phone ? "text-[length:calc(15.5px*var(--cs-text,1))]" : "text-[length:calc(14px*var(--cs-text,1))]"}`}>
          <Markdown text={text ?? c.text} />
          {c.truncated && <Truncated />}
        </div>
      );
    case "text":
      return <Note>Plain text: see it in the editor.</Note>;
    case "image":
      return (
        <div className="grid place-items-center p-4">
          <img data-testid="file-image" src={`data:${c.mime};base64,${c.data}`} alt={view.display} className="max-w-full rounded-lg border border-line" />
        </div>
      );
    case "binary":
      return <Note>Binary file ({formatSize(c.size)}); it can't be shown here.</Note>;
    case "too_large":
      return <Note>Too large to show here ({formatSize(c.size)}).</Note>;
    case "missing":
      return <Note>This file no longer exists.</Note>;
  }
}

function Note({ children }: { children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="flex flex-col items-center gap-2 px-6 py-10 text-center text-[length:calc(13px*var(--cs-text,1))] text-subtle">
      <FileText size={22} strokeWidth={1.6} />
      {children}
    </div>
  );
}

/** Where a diff line belongs. File headers (`diff`, `index`, `---`, `+++`)
 * come before a file's first hunk; inside a hunk, `---` is a removed line. */
type LineKind = "section" | "header" | "hunk" | "added" | "removed" | "context";

const UNCOMMITTED_HEADER = "Uncommitted changes";

function classify(lines: string[]): LineKind[] {
  let inHeader = true;
  return lines.map((line) => {
    if (line === UNCOMMITTED_HEADER) {
      inHeader = true;
      return "section";
    }
    if (line.startsWith("diff ") || line.startsWith("commit ")) {
      inHeader = true;
      return line.startsWith("commit ") ? "section" : "header";
    }
    if (line.startsWith("@@")) {
      inHeader = false;
      return "hunk";
    }
    if (inHeader) return "header";
    if (line.startsWith("+")) return "added";
    if (line.startsWith("-")) return "removed";
    return "context";
  });
}

const LINE_CLASS: Record<LineKind, string> = {
  section: "mt-2 border-y border-line bg-raised px-4 py-1 font-semibold text-fg",
  header: "px-4 text-subtle",
  hunk: "bg-accent-soft px-4 text-accent-ink",
  added: "bg-ok/12 px-4 text-fg",
  removed: "bg-danger-soft px-4 text-fg",
  context: "px-4 text-dim",
};

function DiffView({ diff, phone }: { diff: NonNullable<FileView["diff"]>; phone: boolean }): React.JSX.Element {
  const lines = useMemo(() => diff.text.replace(/\n$/, "").split("\n"), [diff.text]);
  const kinds = useMemo(() => classify(lines), [lines]);
  return (
    <div data-testid="file-diff">
      <p className={`border-b border-line px-4 py-2 text-subtle ${phone ? "text-[length:calc(13.5px*var(--cs-text,1))]" : "text-[length:calc(12px*var(--cs-text,1))]"}`}>
        {diff.source === "uncommitted"
          ? "Uncommitted changes"
          : diff.source === "committed"
            ? "Committed during this session"
            : "Committed during this session, then uncommitted changes"}
      </p>
      <div className={`min-w-max py-1 font-mono leading-[1.6] ${phone ? "text-[length:calc(13.5px*var(--cs-text,1))]" : "text-[length:calc(12px*var(--cs-text,1))]"}`}>
        {lines.map((line, i) => (
          <div key={i} data-line={kinds[i]} className={`whitespace-pre ${LINE_CLASS[kinds[i]]}`}>
            {line || " "}
          </div>
        ))}
      </div>
      {diff.truncated && <Truncated />}
    </div>
  );
}
