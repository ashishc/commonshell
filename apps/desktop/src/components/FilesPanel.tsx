import { ChevronLeft, Eye, FilePlus2, FileText, Pencil, RefreshCw, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { onSessionEvent, sessions, type FileView, type SessionInfo, type TouchedFile } from "../sessions";
import { Markdown } from "./Markdown";

// The files a session touched (read, edited or wrote), and one file at a
// time: its git diff when it has changes, the file itself (Markdown rendered,
// code highlighted, images shown), or its raw text. Docked beside the
// session on the Mac; a tab of its own on the phone.

/** Larger files are shown without highlighting. */
const HIGHLIGHT_MAX = 200 * 1024;

/** What git's two-letter status means, in a word. */
function gitLabel(code: string | null, exists: boolean): string | null {
  if (!exists) return "Deleted";
  if (!code) return null;
  if (code === "??") return "New";
  const c = code.trim()[0];
  return c === "M" ? "Modified" : c === "A" ? "Added" : c === "D" ? "Deleted" : c === "R" ? "Renamed" : "Changed";
}

function splitPath(display: string): { name: string; dir: string } {
  const i = display.lastIndexOf("/");
  return i < 0 ? { name: display, dir: "" } : { name: display.slice(i + 1), dir: display.slice(0, i) };
}

function formatSize(bytes: number): string {
  return bytes < 1024 * 1024 ? `${Math.ceil(bytes / 1024)} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

export function FilesPanel(props: { session: SessionInfo; layout: "docked" | "phone"; onClose?: () => void }): React.JSX.Element {
  const { session } = props;
  const [files, setFiles] = useState<TouchedFile[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [open, setOpen] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      setFiles(await sessions.files(session.id));
      setError(null);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [session.id]);

  // A new session starts on its list; the list follows the session's work.
  useEffect(() => {
    setOpen(null);
    setFiles(null);
    void load();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const off = onSessionEvent((e) => {
      if (!("id" in e) || e.id !== session.id) return;
      if (e.type !== "chat" && e.type !== "chat_reset" && !(e.type === "status" && e.status === "ready")) return;
      clearTimeout(timer);
      timer = setTimeout(() => void load(), 1500);
    });
    return () => {
      clearTimeout(timer);
      off();
    };
  }, [session.id, load]);

  const phone = props.layout === "phone";

  if (open) {
    return <FileDetail sessionId={session.id} path={open} phone={phone} onBack={() => setOpen(null)} />;
  }

  return (
    <div data-testid="files-panel" className="flex h-full min-h-0 flex-col bg-surface">
      <div className="flex h-11 shrink-0 items-center gap-2 border-b border-line px-3">
        <span className="text-[13px] font-semibold">Files</span>
        {files && <span className="text-[12px] text-subtle">{files.length}</span>}
        <span className="flex-1" />
        <button
          type="button"
          aria-label="Refresh files"
          data-testid="files-refresh"
          disabled={loading}
          onClick={() => void load()}
          className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg disabled:opacity-40"
        >
          <RefreshCw size={14} strokeWidth={1.8} className={loading ? "animate-spin" : ""} />
        </button>
        {props.onClose && (
          <button
            type="button"
            aria-label="Close files"
            onClick={props.onClose}
            className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg"
          >
            <X size={15} strokeWidth={1.8} />
          </button>
        )}
      </div>
      {error && <p className="border-b border-line px-3 py-2 text-[12.5px] text-danger">{error}</p>}
      <div className="min-h-0 flex-1 overflow-y-auto">
        {files === null && !error && <p className="px-4 py-6 text-center text-[13px] text-subtle">Loading…</p>}
        {files?.length === 0 && (
          <p className="px-6 py-8 text-center text-[13px] leading-relaxed text-subtle">
            Files Claude reads, edits or writes in this session show up here.
          </p>
        )}
        {files?.map((f) => (
          <FileRow key={f.path} file={f} phone={phone} onOpen={() => setOpen(f.path)} />
        ))}
      </div>
    </div>
  );
}

function FileRow(props: { file: TouchedFile; phone: boolean; onOpen: () => void }): React.JSX.Element {
  const { file } = props;
  const { name, dir } = splitPath(file.display);
  const label = gitLabel(file.git, file.exists);
  const Icon = file.written ? FilePlus2 : file.edited ? Pencil : Eye;
  const did = [file.written && "written", file.edited && "edited", file.read && "read"].filter(Boolean).join(", ");
  return (
    <button
      type="button"
      data-testid="file-row"
      onClick={props.onOpen}
      title={file.path}
      className={`flex w-full items-center gap-2.5 border-b border-line px-3 text-left hover:bg-raised active:bg-raised ${
        props.phone ? "py-3" : "py-2"
      }`}
    >
      <Icon size={14} strokeWidth={1.8} className="shrink-0 text-subtle" aria-label={did} />
      <span className="min-w-0 flex-1">
        <span className={`block truncate font-medium text-fg ${props.phone ? "text-[14.5px]" : "text-[13px]"}`}>{name}</span>
        {dir && <span className="block truncate text-[11.5px] text-subtle">{dir}</span>}
      </span>
      {label && (
        <span
          data-testid="file-git"
          className={`shrink-0 rounded px-1.5 py-0.5 text-[11px] font-medium ${
            label === "Deleted" ? "bg-danger-soft text-danger" : label === "New" || label === "Added" ? "bg-ok/15 text-ok" : "bg-accent-soft text-accent"
          }`}
        >
          {label}
        </span>
      )}
    </button>
  );
}

type Tab = "diff" | "file" | "raw";

function FileDetail(props: { sessionId: string; path: string; phone: boolean; onBack: () => void }): React.JSX.Element {
  const [view, setView] = useState<FileView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab | null>(null);
  const alive = useRef(true);

  useEffect(() => {
    alive.current = true;
    sessions.fileView(props.sessionId, props.path).then(
      (v) => {
        if (!alive.current) return;
        setView(v);
        setTab((t) => t ?? (v.diff ? "diff" : "file"));
      },
      (e) => alive.current && setError(String(e)),
    );
    return () => {
      alive.current = false;
    };
  }, [props.sessionId, props.path]);

  const { name, dir } = splitPath(view?.display ?? props.path);
  const textual = view && (view.content.kind === "text" || view.content.kind === "markdown");
  const tabs: [Tab, string][] = [
    ...(view?.diff ? ([["diff", "Diff"]] as [Tab, string][]) : []),
    ["file", "File"],
    ...(textual ? ([["raw", "Raw"]] as [Tab, string][]) : []),
  ];

  return (
    <div data-testid="file-detail" className="flex h-full min-h-0 flex-col bg-surface">
      <div className="flex h-11 shrink-0 items-center gap-1.5 border-b border-line px-2">
        <button
          type="button"
          aria-label="Back to files"
          data-testid="file-back"
          onClick={props.onBack}
          className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg"
        >
          <ChevronLeft size={17} strokeWidth={1.9} />
        </button>
        <span className="min-w-0 flex-1" title={view?.path ?? props.path}>
          <span className="block truncate text-[13px] font-semibold">{name}</span>
          {dir && <span className="block truncate text-[11px] text-subtle">{dir}</span>}
        </span>
      </div>
      {view && (
        <div role="tablist" className="flex shrink-0 gap-1 border-b border-line px-2 py-1.5">
          {tabs.map(([id, label]) => (
            <button
              key={id}
              type="button"
              role="tab"
              data-testid={`file-tab-${id}`}
              aria-selected={tab === id}
              onClick={() => setTab(id)}
              className={`rounded-md px-2.5 py-1 text-[12.5px] font-medium ${tab === id ? "bg-raised text-fg" : "text-dim hover:text-fg"}`}
            >
              {label}
            </button>
          ))}
        </div>
      )}
      <div className="min-h-0 flex-1 overflow-auto">
        {!view && !error && <p className="px-4 py-6 text-center text-[13px] text-subtle">Loading…</p>}
        {error && <p className="px-4 py-3 text-[12.5px] text-danger">{error}</p>}
        {view && tab === "diff" && view.diff && <DiffView diff={view.diff} />}
        {view && tab === "file" && <Rendered view={view} />}
        {view && tab === "raw" && textual && <Raw text={(view.content as { text: string }).text} />}
      </div>
    </div>
  );
}

function Truncated(): React.JSX.Element {
  return <p className="border-t border-line px-4 py-2 text-[12px] text-subtle">Cut short: the rest is on your Mac.</p>;
}

function Raw({ text }: { text: string }): React.JSX.Element {
  return (
    <pre data-testid="file-raw" className="px-4 py-3 font-mono text-[12px] leading-relaxed whitespace-pre text-fg">
      {text}
    </pre>
  );
}

/** A code fence long enough not to be closed by the text inside it. */
function fenced(text: string, language: string | null): string {
  const longest = Math.max(2, ...(text.match(/`{3,}/g) ?? []).map((m) => m.length));
  const fence = "`".repeat(longest + 1);
  return `${fence}${language ?? ""}\n${text}\n${fence}`;
}

function Rendered({ view }: { view: FileView }): React.JSX.Element {
  const c = view.content;
  const code = useMemo(
    () => (c.kind === "text" && c.text.length <= HIGHLIGHT_MAX ? fenced(c.text, view.language) : null),
    [c, view.language],
  );
  switch (c.kind) {
    case "markdown":
      return (
        <div data-testid="file-markdown" className="px-5 py-4 text-[14px] text-fg">
          <Markdown text={c.text} />
          {c.truncated && <Truncated />}
        </div>
      );
    case "text":
      return code ? (
        <div data-testid="file-code" className="px-3 py-3 text-[13px]">
          <Markdown text={code} />
          {c.truncated && <Truncated />}
        </div>
      ) : (
        <>
          <Raw text={c.text} />
          {c.truncated && <Truncated />}
        </>
      );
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
    <div className="flex flex-col items-center gap-2 px-6 py-10 text-center text-[13px] text-subtle">
      <FileText size={22} strokeWidth={1.6} />
      {children}
    </div>
  );
}

function lineClass(line: string): string {
  if (line.startsWith("commit ")) return "mt-2 border-y border-line bg-raised px-4 py-1 font-semibold text-fg";
  if (line.startsWith("+++") || line.startsWith("---") || line.startsWith("diff ") || line.startsWith("index ") || line.startsWith("new file") || line.startsWith("deleted file")) {
    return "px-4 text-subtle";
  }
  if (line.startsWith("@@")) return "bg-accent-soft px-4 text-accent";
  if (line.startsWith("+")) return "bg-ok/12 px-4 text-fg";
  if (line.startsWith("-")) return "bg-danger-soft px-4 text-fg";
  return "px-4 text-dim";
}

function DiffView({ diff }: { diff: NonNullable<FileView["diff"]> }): React.JSX.Element {
  const lines = useMemo(() => diff.text.replace(/\n$/, "").split("\n"), [diff.text]);
  return (
    <div data-testid="file-diff">
      <p className="border-b border-line px-4 py-2 text-[12px] text-subtle">
        {diff.source === "uncommitted" ? "Uncommitted changes" : "Committed during this session"}
      </p>
      <div className="min-w-max py-1 font-mono text-[12px] leading-[1.6]">
        {lines.map((line, i) => (
          <div key={i} className={`whitespace-pre ${lineClass(line)}`}>
            {line || " "}
          </div>
        ))}
      </div>
      {diff.truncated && <Truncated />}
    </div>
  );
}
