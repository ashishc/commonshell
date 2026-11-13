import {
  CaseSensitive,
  Copy,
  Eye,
  FilePlus,
  FilePlus2,
  FileText,
  FolderOpen,
  FolderPlus,
  Maximize2,
  Minimize2,
  Pencil,
  RefreshCw,
  Regex,
  Search,
  Trash2,
  Undo2,
  Upload,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { draftPaths, dropDraft, dropDraftsUnder, moveDrafts, onDrafts } from "../fileDrafts";
import {
  onSessionEvent,
  sessions,
  type DirEntry,
  type OnConflict,
  type SearchHit,
  type SearchResult,
  type SessionInfo,
  type TouchedFile,
} from "../sessions";
import type { Jump } from "./FileEditor";
import { FileDetail } from "./FileDetail";
import { FileTree, parentOf } from "./FileTree";
import { badName, Dialog, Menu, NamePrompt, type MenuItem } from "./FileUi";

// The session's files: the folder as a tree (or just what the session
// touched), search by name or contents, and the file picked, to edit, see
// and diff. Side by side when there's room (the divider between them
// drags), one at a time when narrow (the phone). Files can be made,
// renamed, moved, deleted (to the Trash on the Mac) and uploaded (from the
// phone or a file picker; dropped from Finder on the Mac).

/** Uploads are at most this large (pf_session::workspace::MAX_UPLOAD). */
const MAX_UPLOAD = 10 * 1024 * 1024;

type Mode = "all" | "session";
type Open = { path: string; jump: Jump | null };
type Pending = { name: string; path: string; data?: string; source?: string };
type DialogState =
  | { kind: "create"; dir: boolean; in: string }
  | { kind: "rename"; path: string }
  | { kind: "delete"; paths: string[]; failed?: string }
  | { kind: "conflicts"; items: Pending[]; folder: string };

function store<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

function keep(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* not kept */
  }
}

function nameOf(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

/** What git's two-letter status means, in a word. */
function gitLabel(code: string | null, exists: boolean): string | null {
  if (!exists) return "Deleted";
  if (!code) return null;
  if (code === "??") return "New";
  const c = code.trim()[0];
  return c === "M" ? "Modified" : c === "A" ? "Added" : c === "D" ? "Deleted" : c === "R" ? "Renamed" : "Changed";
}

function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).replace(/^data:[^,]*,/, ""));
    r.onerror = () => reject(r.error ?? new Error("couldn't read the file"));
    r.readAsDataURL(file);
  });
}

export function FilesPanel(props: {
  session: SessionInfo;
  layout: "docked" | "phone";
  onClose?: () => void;
  /** Docked: fill the window instead of sitting beside the session. */
  maximized?: boolean;
  onMaximize?: () => void;
}): React.JSX.Element {
  const { session } = props;
  const phone = props.layout === "phone";
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [mode, setMode] = useState<Mode>(() => store<Mode>("pf.files.mode", "all"));
  const [open, setOpen] = useState<Open | null>(null);
  const [tick, setTick] = useState(0);
  const [root, setRoot] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  /** Where new files and uploads go: the folder last picked (or the root). */
  const [folder, setFolder] = useState("");
  const [reveal, setReveal] = useState<string | null>(null);
  const [drafts, setDrafts] = useState(draftPaths);
  const [menu, setMenu] = useState<{ at: { x: number; y: number }; items: MenuItem[] } | null>(null);
  const [dialog, setDialog] = useState<DialogState | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [treeWidth, setTreeWidth] = useState(() => store("pf.files.treeWidth", 270));
  const [dropTarget, setDropTarget] = useState<string | null>(null);
  const upload = useRef<HTMLInputElement>(null);
  const uploadInto = useRef("");

  useEffect(() => onDrafts(() => setDrafts(draftPaths())), []);
  useEffect(() => keep("pf.files.mode", mode), [mode]);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    setWidth(el.clientWidth);
    return () => ro.disconnect();
  }, []);
  /** Side by side when there's room for both. */
  const split = width >= (phone ? 700 : 560);

  // A new session starts fresh.
  useEffect(() => {
    setOpen(null);
    setSelected(new Set());
    setFolder("");
    setRoot(null);
  }, [session.id]);

  // A message for a few seconds.
  useEffect(() => {
    if (!status) return;
    const t = setTimeout(() => setStatus(null), 5000);
    return () => clearTimeout(t);
  }, [status]);

  // Files follow the session's work (a finished tool call may have changed
  // some), someone's changes here or on a phone, and coming back to the app.
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const soon = () => {
      timer ??= setTimeout(() => {
        timer = undefined;
        setTick((t) => t + 1);
      }, 800);
    };
    const off = onSessionEvent((e) => {
      if (!("id" in e) || e.id !== session.id) return;
      const finished = e.type === "chat" && e.item.kind === "tool_result";
      if (finished || e.type === "files" || e.type === "chat_reset" || (e.type === "status" && e.status === "ready")) soon();
    });
    const back = () => document.visibilityState === "visible" && soon();
    window.addEventListener("focus", back);
    document.addEventListener("visibilitychange", back);
    return () => {
      clearTimeout(timer);
      off();
      window.removeEventListener("focus", back);
      document.removeEventListener("visibilitychange", back);
    };
  }, [session.id]);

  // Search: names, or with `contents`, lines in files.
  const [query, setQuery] = useState("");
  const [contents, setContents] = useState(() => store("pf.files.contents", false));
  const [matchCase, setMatchCase] = useState(false);
  const [regex, setRegex] = useState(false);
  const [found, setFound] = useState<SearchResult | null>(null);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [searching, setSearching] = useState(false);
  const searchRequest = useRef(0);
  useEffect(() => keep("pf.files.contents", contents), [contents]);
  useEffect(() => {
    const mine = ++searchRequest.current;
    if (!query.trim()) {
      setFound(null);
      setSearchError(null);
      setSearching(false);
      return;
    }
    setSearching(true);
    const t = setTimeout(() => {
      sessions.fileSearch(session.id, query, { contents, case: matchCase, regex }).then(
        (r) => {
          if (mine !== searchRequest.current) return;
          setFound(r);
          setSearchError(null);
          setSearching(false);
        },
        (e) => {
          if (mine !== searchRequest.current) return;
          setFound(null);
          setSearchError(String(e));
          setSearching(false);
        },
      );
    }, 250);
    return () => clearTimeout(t);
    // A change on disk searches again.
  }, [session.id, query, contents, matchCase, regex, tick]);

  const openFile = useCallback((path: string, jump: Jump | null = null) => {
    setOpen({ path, jump });
    setReveal(path);
  }, []);

  /** The folder for new files: `""` is the session folder. */
  const folderOf = (entry: DirEntry) => (entry.dir ? entry.path : parentOf(entry.path));
  const shownFolder = (dir: string) => (!dir || dir === root ? "the session folder" : root && dir.startsWith(root + "/") ? dir.slice(root.length + 1) : dir);

  const copyPath = (path: string) =>
    void navigator.clipboard.writeText(path).then(
      () => setStatus("Path copied."),
      () => setStatus("Couldn't copy the path."),
    );
  const revealInFinder = (path: string) =>
    void import("@tauri-apps/plugin-opener").then((o) => o.revealItemInDir(path)).catch((e) => setStatus(String(e)));

  const pickUpload = (dir: string) => {
    uploadInto.current = dir;
    upload.current?.click();
  };

  const itemsFor = (path: string, dir: boolean): MenuItem[] => {
    const many = selected.size > 1 && selected.has(path);
    if (many) {
      const paths = [...selected];
      return [
        { label: `Delete ${paths.length} items`, icon: Trash2, danger: true, testid: "menu-delete", onSelect: () => setDialog({ kind: "delete", paths }) },
        { label: "Copy paths", icon: Copy, onSelect: () => copyPath(paths.join("\n")) },
      ];
    }
    return [
      ...(dir
        ? [
            { label: "New file", icon: FilePlus, testid: "menu-new-file", onSelect: () => setDialog({ kind: "create", dir: false, in: path }) },
            { label: "New folder", icon: FolderPlus, testid: "menu-new-folder", onSelect: () => setDialog({ kind: "create", dir: true, in: path }) },
            { label: "Upload here", icon: Upload, testid: "menu-upload", onSelect: () => pickUpload(path) },
          ]
        : [{ label: "Open", icon: FileText, onSelect: () => openFile(path) }]),
      { label: "Rename or move", icon: Pencil, testid: "menu-rename", onSelect: () => setDialog({ kind: "rename", path }) },
      ...(!dir && drafts.has(path)
        ? [{ label: "Discard unsaved edits", icon: Undo2, onSelect: () => (dropDraft(path), setTick((t) => t + 1)) }]
        : []),
      { label: "Copy path", icon: Copy, onSelect: () => copyPath(path) },
      ...(phone ? [] : [{ label: "Show in Finder", icon: FolderOpen, onSelect: () => revealInFinder(path) }]),
      { label: "Delete", icon: Trash2, danger: true, testid: "menu-delete", onSelect: () => setDialog({ kind: "delete", paths: [path] }) },
    ];
  };

  const changed = (message: string) => {
    setStatus(message);
    setTick((t) => t + 1);
  };

  const create = async (dir: boolean, inside: string, name: string) => {
    setDialog(null);
    try {
      const path = await sessions.fileCreate(session.id, inside ? `${inside}/${name}` : name, dir);
      changed(`Created ${name}.`);
      if (dir) setReveal(path + "/x");
      else openFile(path);
    } catch (e) {
      setStatus(String(e));
    }
  };

  const rename = async (from: string, to: string) => {
    setDialog(null);
    try {
      const path = await sessions.fileRename(session.id, from, `${parentOf(from)}/${to}`);
      moveDrafts(from, path);
      setOpen((o) => (o && (o.path === from || o.path.startsWith(from + "/")) ? { path: path + o.path.slice(from.length), jump: null } : o));
      setSelected(new Set());
      setReveal(path);
      changed(`Renamed to ${to}.`);
    } catch (e) {
      setStatus(String(e));
    }
  };

  const remove = async (paths: string[], permanent: boolean) => {
    try {
      await sessions.fileDelete(session.id, paths, permanent);
      setDialog(null);
      paths.forEach(dropDraftsUnder);
      setOpen((o) => (o && paths.some((p) => o.path === p || o.path.startsWith(p + "/")) ? null : o));
      setSelected(new Set());
      const what = paths.length === 1 ? nameOf(paths[0]) : `${paths.length} items`;
      changed(permanent ? `Deleted ${what}.` : phone ? `Moved ${what} to the Trash on your Mac.` : `Moved ${what} to the Trash.`);
    } catch (e) {
      setDialog({ kind: "delete", paths, failed: String(e) });
    }
  };

  /** Send files (picked, or dropped from Finder); names already taken are asked about together. */
  const send = async (items: Pending[], into: string, how: OnConflict) => {
    const taken: Pending[] = [];
    let done = 0;
    let last: string | null = null;
    for (const [i, item] of items.entries()) {
      if (items.length > 1) setStatus(`Uploading ${i + 1} of ${items.length}…`);
      try {
        const r = item.source
          ? (await sessions.fileImport(session.id, into, [item.source], how))[0]
          : await sessions.fileUpload(session.id, item.path, item.data ?? "", how);
        if (r?.conflict) taken.push(item);
        else {
          done++;
          last = r?.path ?? last;
        }
      } catch (e) {
        setStatus(`${item.name}: ${String(e)}`);
        return;
      }
    }
    if (done) changed(`${how === "replace" ? "Replaced" : "Uploaded"} ${done === 1 ? items.find((i) => !taken.includes(i))?.name : `${done} files`} to ${shownFolder(into)}.`);
    // Show where it went: its folder opens.
    if (last) setReveal(last);
    if (taken.length) setDialog({ kind: "conflicts", items: taken, folder: into });
  };

  const uploadPicked = async (files: FileList) => {
    const into = uploadInto.current;
    const items: Pending[] = [];
    const tooBig: string[] = [];
    for (const f of Array.from(files)) {
      if (f.size > MAX_UPLOAD) {
        tooBig.push(f.name);
        continue;
      }
      const rel = f.webkitRelativePath || f.name;
      items.push({ name: f.name, path: into ? `${into}/${rel}` : rel, data: await readBase64(f) });
    }
    if (tooBig.length) setStatus(`Too large to upload (10 MB at most): ${tooBig.join(", ")}`);
    if (items.length) await send(items, into, "ask");
  };

  // Files dropped from Finder (the Mac window only): onto a folder, or into the folder last picked.
  const sendRef = useRef(send);
  sendRef.current = send;
  const dropState = useRef({ folder, root });
  dropState.current = { folder, root };
  useEffect(() => {
    if (phone) return;
    let off: (() => void) | undefined;
    let alive = true;
    const targetAt = (x: number, y: number): string | null => {
      const el = document.elementFromPoint(x / devicePixelRatio, y / devicePixelRatio);
      if (!el || !box.current?.contains(el)) return null;
      const row = el.closest<HTMLElement>("[data-testid=tree-row]");
      if (row?.dataset.path) return row.dataset.dir ? row.dataset.path : parentOf(row.dataset.path);
      return dropState.current.folder || dropState.current.root || "";
    };
    import("@tauri-apps/api/webview")
      .then(({ getCurrentWebview }) =>
        getCurrentWebview().onDragDropEvent((e) => {
          const p = e.payload;
          if (p.type === "leave") return setDropTarget(null);
          const target = targetAt(p.position.x, p.position.y);
          if (p.type === "over" || p.type === "enter") return setDropTarget(target);
          setDropTarget(null);
          if (target === null || !p.paths.length) return;
          const into = target === dropState.current.root ? "" : target;
          void sendRef.current(p.paths.map((s) => ({ name: nameOf(s), path: s, source: s })), into, "ask");
        }),
      )
      .then((unlisten) => {
        if (alive) off = unlisten;
        else unlisten();
      })
      .catch(() => {
        /* no Tauri window (tests) */
      });
    return () => {
      alive = false;
      off?.();
    };
  }, [phone]);

  // ⌘⌫ (or Delete) deletes what's selected in the tree; F2 renames it.
  const onKey = (e: React.KeyboardEvent) => {
    if (!(e.target as HTMLElement).closest("[data-testid=file-tree]") || !selected.size) return;
    if ((e.key === "Backspace" && (e.metaKey || e.ctrlKey)) || e.key === "Delete") {
      e.preventDefault();
      setDialog({ kind: "delete", paths: [...selected] });
    } else if (e.key === "F2" && selected.size === 1) {
      e.preventDefault();
      setDialog({ kind: "rename", path: [...selected][0] });
    }
  };

  const startDivider = (e: React.PointerEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const start = treeWidth;
    const max = Math.max(200, width - 300);
    const move = (ev: PointerEvent) => setTreeWidth(Math.min(max, Math.max(180, start + ev.clientX - startX)));
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      setTreeWidth((w) => (keep("pf.files.treeWidth", w), w));
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const icon = phone ? "size-10" : "size-7";
  const iconButton = `grid ${icon} shrink-0 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg active:bg-raised disabled:opacity-40`;
  const iconSize = phone ? 19 : 15;
  const newIn = folder || "";

  const list = (
    <div data-testid="files-panel" className="flex h-full min-h-0 flex-col bg-surface" onKeyDown={onKey}>
      <div className={`flex shrink-0 items-center gap-0.5 border-b border-line pr-1.5 pl-3 ${phone ? "h-14" : "h-11"}`}>
        <span className={`min-w-0 flex-1 truncate font-semibold ${phone ? "text-[length:calc(16px*var(--pf-text,1))]" : "text-[length:calc(13px*var(--pf-text,1))]"}`} title={root ?? session.cwd}>
          {root ? nameOf(root) || root : "Files"}
        </span>
        <button type="button" aria-label="New file" title="New file" data-testid="files-new-file" className={iconButton} onClick={() => setDialog({ kind: "create", dir: false, in: newIn })}>
          <FilePlus size={iconSize} strokeWidth={1.8} />
        </button>
        <button type="button" aria-label="New folder" title="New folder" data-testid="files-new-folder" className={iconButton} onClick={() => setDialog({ kind: "create", dir: true, in: newIn })}>
          <FolderPlus size={iconSize} strokeWidth={1.8} />
        </button>
        <button type="button" aria-label="Upload files" title={phone ? undefined : "Upload files (or drop them here from Finder)"} data-testid="files-upload" className={iconButton} onClick={() => pickUpload(newIn)}>
          <Upload size={iconSize} strokeWidth={1.8} />
        </button>
        <button type="button" aria-label="Refresh files" data-testid="files-refresh" className={iconButton} onClick={() => setTick((t) => t + 1)}>
          <RefreshCw size={iconSize - 1} strokeWidth={1.8} />
        </button>
        {props.onMaximize && (
          <button type="button" aria-label={props.maximized ? "Show the session too" : "Fill the window"} title={props.maximized ? "Show the session too" : "Fill the window"} data-testid="files-maximize" className={iconButton} onClick={props.onMaximize}>
            {props.maximized ? <Minimize2 size={iconSize - 1} strokeWidth={1.8} /> : <Maximize2 size={iconSize - 1} strokeWidth={1.8} />}
          </button>
        )}
        {props.onClose && (
          <button type="button" aria-label="Close files" className={iconButton} onClick={props.onClose}>
            <X size={iconSize} strokeWidth={1.8} />
          </button>
        )}
      </div>

      <div className="shrink-0 border-b border-line p-2">
        <div className={`flex items-center gap-1 rounded-lg border border-line bg-canvas pl-2.5 focus-within:border-accent ${phone ? "h-11" : "h-8"}`}>
          <Search size={phone ? 17 : 14} strokeWidth={1.8} className="shrink-0 text-subtle" />
          <input
            data-testid="files-search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setQuery("")}
            placeholder={contents ? "Search in files" : "Find a file"}
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
            className={`min-w-0 flex-1 bg-transparent text-fg outline-none placeholder:text-subtle ${phone ? "text-[length:calc(15.5px*var(--pf-text,1))]" : "text-[length:calc(13px*var(--pf-text,1))]"}`}
          />
          {query && (
            <button type="button" aria-label="Clear search" onClick={() => setQuery("")} className="grid size-6 place-items-center rounded text-subtle hover:text-fg">
              <X size={13} strokeWidth={2} />
            </button>
          )}
          <Toggle phone={phone} on={matchCase} label="Match case" testid="search-case" onClick={() => setMatchCase((v) => !v)}>
            <CaseSensitive size={phone ? 19 : 16} strokeWidth={1.8} />
          </Toggle>
          <Toggle phone={phone} on={regex} label="Regular expression" testid="search-regex" onClick={() => setRegex((v) => !v)}>
            <Regex size={phone ? 17 : 14} strokeWidth={1.8} />
          </Toggle>
        </div>
        <div className={`mt-2 flex gap-1 rounded-lg bg-canvas p-0.5 ${phone ? "text-[length:calc(14.5px*var(--pf-text,1))]" : "text-[length:calc(12px*var(--pf-text,1))]"}`} role="tablist">
          {query.trim()
            ? (
                [
                  [false, "File names"],
                  [true, "Contents"],
                ] as const
              ).map(([c, label]) => (
                <Segment key={label} phone={phone} on={contents === c} testid={`search-${c ? "contents" : "names"}`} onClick={() => setContents(c)}>
                  {label}
                </Segment>
              ))
            : (
                [
                  ["all", "All files"],
                  ["session", "This session"],
                ] as const
              ).map(([m, label]) => (
                <Segment key={m} phone={phone} on={mode === m} testid={`files-mode-${m}`} onClick={() => setMode(m)}>
                  {label}
                </Segment>
              ))}
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto">
        {query.trim() ? (
          <SearchResults
            found={found}
            error={searchError}
            searching={searching}
            contents={contents}
            phone={phone}
            openPath={open?.path ?? null}
            onOpen={(h) => openFile(h.path, h.line ? { line: h.line, column: h.column, len: h.len } : null)}
          />
        ) : mode === "session" ? (
          <TouchedList sessionId={session.id} tick={tick} phone={phone} openPath={open?.path ?? null} onOpen={(p) => openFile(p)} />
        ) : (
          <FileTree
            key={session.id}
            sessionId={session.id}
            cwd={session.cwd}
            phone={phone}
            tick={tick}
            openPath={open?.path ?? null}
            selected={selected}
            drafts={drafts}
            reveal={reveal}
            dropTarget={dropTarget}
            onRoot={setRoot}
            onOpen={(p) => openFile(p)}
            onSelect={(e, add) => {
              setFolder(folderOf(e));
              setSelected((cur) => {
                if (!add) return new Set([e.path]);
                const next = new Set(cur);
                if (next.has(e.path)) next.delete(e.path);
                else next.add(e.path);
                return next;
              });
            }}
            onMenu={(e, at) => {
              if (!selected.has(e.path)) setSelected(new Set([e.path]));
              setFolder(folderOf(e));
              setMenu({ at, items: itemsFor(e.path, e.dir) });
            }}
          />
        )}
      </div>
      {status && (
        <p data-testid="files-status" role="status" className={`shrink-0 border-t border-line bg-canvas px-3 py-2 text-fg ${phone ? "text-[length:calc(14px*var(--pf-text,1))]" : "text-[length:calc(12px*var(--pf-text,1))]"}`}>
          {status}
        </p>
      )}
    </div>
  );

  const detail = open && (
    <FileDetail
      key={open.path}
      sessionId={session.id}
      path={open.path}
      jump={open.jump}
      phone={phone}
      tick={tick}
      onBack={split ? undefined : () => setOpen(null)}
      onMenu={(path, at) => setMenu({ at, items: itemsFor(path, false).filter((i) => i.label !== "Open") })}
      onStatus={setStatus}
    />
  );

  return (
    <div ref={box} className="relative flex h-full min-h-0 bg-surface">
      {split ? (
        <>
          <div style={{ width: treeWidth }} className="h-full min-h-0 shrink-0">
            {list}
          </div>
          <div
            role="separator"
            aria-orientation="vertical"
            aria-label="Resize the file list"
            data-testid="files-divider"
            onPointerDown={startDivider}
            onDoubleClick={() => (setTreeWidth(270), keep("pf.files.treeWidth", 270))}
            className="relative w-px shrink-0 cursor-col-resize bg-line after:absolute after:inset-y-0 after:-right-1 after:-left-1 after:content-[''] hover:bg-accent"
          />
          <div className="h-full min-h-0 min-w-0 flex-1">
            {detail ?? (
              <div className="flex h-full flex-col items-center justify-center gap-2 px-8 text-center text-[length:calc(13px*var(--pf-text,1))] text-subtle">
                <FileText size={24} strokeWidth={1.5} />
                Pick a file to see or edit it.
                {!phone && <span className="text-[length:calc(12px*var(--pf-text,1))]">Drop files here from Finder to upload them.</span>}
              </div>
            )}
          </div>
        </>
      ) : (
        <div className="h-full min-h-0 w-full">{detail ?? list}</div>
      )}

      <input
        ref={upload}
        type="file"
        multiple
        hidden
        data-testid="files-upload-input"
        onChange={(e) => {
          const files = e.target.files;
          if (files?.length) void uploadPicked(files);
          e.target.value = "";
        }}
      />
      {/* Narrow, a file open: messages still show. */}
      {!split && open && status && (
        <p data-testid="files-status" role="status" className="absolute inset-x-3 bottom-3 rounded-lg bg-ink px-3 py-2 text-[length:calc(14px*var(--pf-text,1))] text-ink-fg shadow-pop">
          {status}
        </p>
      )}

      {menu && <Menu at={menu.at} items={menu.items} phone={phone} onClose={() => setMenu(null)} />}
      {dialog?.kind === "create" && (
        <NamePrompt
          title={dialog.dir ? "New folder" : "New file"}
          hint={`In ${shownFolder(dialog.in)}. Use / to make folders too.`}
          initial=""
          action="Create"
          phone={phone}
          check={badName}
          onDone={(name) => void create(dialog.dir, dialog.in, name)}
          onCancel={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "rename" && (
        <NamePrompt
          title="Rename or move"
          hint="A new name, or a path to move it (relative to its folder, ../ isn't allowed)."
          initial={nameOf(dialog.path)}
          action="Rename"
          phone={phone}
          check={(n) => badName(n) ?? (n === nameOf(dialog.path) ? "That's its name already." : null)}
          onDone={(name) => void rename(dialog.path, name)}
          onCancel={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "delete" && (
        <Dialog
          title={dialog.failed ? "Couldn't move it to the Trash" : dialog.paths.length === 1 ? `Delete ${nameOf(dialog.paths[0])}?` : `Delete ${dialog.paths.length} items?`}
          phone={phone}
          onCancel={() => setDialog(null)}
          actions={
            dialog.failed
              ? [
                  { label: "Cancel", onClick: () => setDialog(null) },
                  { label: "Delete for good", kind: "danger", testid: "delete-permanent", onClick: () => void remove(dialog.paths, true) },
                ]
              : [
                  { label: "Cancel", onClick: () => setDialog(null) },
                  { label: "Move to Trash", kind: "danger", testid: "delete-confirm", onClick: () => void remove(dialog.paths, false) },
                ]
          }
        >
          {dialog.failed ? (
            <p>
              {dialog.failed}
              <br />
              Delete it for good instead? That can't be undone.
            </p>
          ) : (
            <p>
              {phone ? "It goes to the Trash on your Mac" : "It goes to the Trash"}, so you can put it back from there.
              {dialog.paths.some((p) => drafts.has(p)) && " Its unsaved edits are thrown away."}
            </p>
          )}
        </Dialog>
      )}
      {dialog?.kind === "conflicts" && (
        <Dialog
          title={dialog.items.length === 1 ? `${dialog.items[0].name} is already there` : `${dialog.items.length} files are already there`}
          phone={phone}
          onCancel={() => setDialog(null)}
          actions={[
            { label: "Skip", testid: "conflict-skip", onClick: () => setDialog(null) },
            { label: "Keep both", testid: "conflict-keep-both", onClick: () => (setDialog(null), void send(dialog.items, dialog.folder, "keep_both")) },
            { label: "Replace", kind: "danger", testid: "conflict-replace", onClick: () => (setDialog(null), void send(dialog.items, dialog.folder, "replace")) },
          ]}
        >
          <p>
            In {shownFolder(dialog.folder)}: {dialog.items.map((i) => i.name).join(", ")}. Replace{" "}
            {dialog.items.length === 1 ? "it" : "them"}, or keep both (the new {dialog.items.length === 1 ? "one gets" : "ones get"} a number)?
          </p>
        </Dialog>
      )}
    </div>
  );
}

function Toggle(props: { phone: boolean; on: boolean; label: string; testid: string; onClick: () => void; children: React.ReactNode }): React.JSX.Element {
  return (
    <button
      type="button"
      aria-label={props.label}
      aria-pressed={props.on}
      title={props.label}
      data-testid={props.testid}
      onClick={props.onClick}
      className={`grid shrink-0 place-items-center rounded-md ${props.phone ? "size-9" : "size-6"} ${
        props.on ? "bg-accent-soft text-accent" : "text-subtle hover:text-fg"
      }`}
    >
      {props.children}
    </button>
  );
}

function Segment(props: { phone: boolean; on: boolean; testid: string; onClick: () => void; children: React.ReactNode }): React.JSX.Element {
  return (
    <button
      type="button"
      role="tab"
      aria-selected={props.on}
      data-testid={props.testid}
      onClick={props.onClick}
      className={`flex-1 rounded-md font-medium ${props.phone ? "py-2" : "py-1"} ${props.on ? "bg-surface text-fg shadow-card" : "text-dim hover:text-fg"}`}
    >
      {props.children}
    </button>
  );
}

function SearchResults(props: {
  found: SearchResult | null;
  error: string | null;
  searching: boolean;
  contents: boolean;
  phone: boolean;
  openPath: string | null;
  onOpen: (hit: SearchHit) => void;
}): React.JSX.Element {
  const { found, phone } = props;
  // Contents: matches grouped under their file.
  const groups = useMemo(() => {
    const out: { path: string; display: string; hits: SearchHit[] }[] = [];
    for (const h of found?.hits ?? []) {
      const last = out.at(-1);
      if (last?.path === h.path) last.hits.push(h);
      else out.push({ path: h.path, display: h.display, hits: [h] });
    }
    return out;
  }, [found]);
  if (props.error) return <p className="px-4 py-3 text-[length:calc(12.5px*var(--pf-text,1))] text-danger">{props.error}</p>;
  if (!found) return <p className="px-4 py-6 text-center text-[length:calc(13px*var(--pf-text,1))] text-subtle">{props.searching ? "Searching…" : ""}</p>;
  const summary = props.contents
    ? `${found.hits.length} ${found.hits.length === 1 ? "match" : "matches"} in ${found.files} ${found.files === 1 ? "file" : "files"}`
    : `${found.hits.length} ${found.hits.length === 1 ? "file" : "files"}`;
  return (
    <div data-testid="search-results">
      <p className={`px-3 py-1.5 text-subtle ${phone ? "text-[length:calc(13px*var(--pf-text,1))]" : "text-[length:calc(11.5px*var(--pf-text,1))]"}`}>
        {found.hits.length ? summary : "Nothing found."}
        {found.truncated && " (stopped early: narrow the search)"}
        {" · "}files git ignores aren't searched
      </p>
      {props.contents
        ? groups.map((g) => (
            <div key={g.path}>
              <p className={`truncate px-3 pt-2 pb-0.5 font-medium text-fg ${phone ? "text-[length:calc(14px*var(--pf-text,1))]" : "text-[length:calc(12.5px*var(--pf-text,1))]"}`} title={g.path}>
                {g.display}
              </p>
              {g.hits.map((h, i) => (
                <button
                  key={i}
                  type="button"
                  data-testid="search-hit"
                  onClick={() => props.onOpen(h)}
                  className={`flex w-full items-baseline gap-2 px-3 text-left hover:bg-raised active:bg-raised ${phone ? "py-2" : "py-0.5"}`}
                >
                  <span className={`w-8 shrink-0 text-right font-mono text-subtle ${phone ? "text-[length:calc(12px*var(--pf-text,1))]" : "text-[length:calc(11px*var(--pf-text,1))]"}`}>{h.line}</span>
                  <span className={`min-w-0 flex-1 truncate font-mono text-dim ${phone ? "text-[length:calc(13px*var(--pf-text,1))]" : "text-[length:calc(11.5px*var(--pf-text,1))]"}`}>
                    {(h.text ?? "").slice(0, h.start).trimStart()}
                    <mark className="rounded-sm bg-[var(--syn-match)] text-fg">{(h.text ?? "").slice(h.start, h.start + h.len)}</mark>
                    {(h.text ?? "").slice(h.start + h.len)}
                  </span>
                </button>
              ))}
            </div>
          ))
        : found.hits.map((h) => {
            const i = h.display.lastIndexOf("/");
            return (
              <button
                key={h.path}
                type="button"
                data-testid="search-hit"
                onClick={() => props.onOpen(h)}
                className={`flex w-full flex-col px-3 text-left hover:bg-raised active:bg-raised ${phone ? "py-2.5" : "py-1"} ${
                  h.path === props.openPath ? "bg-raised" : ""
                }`}
              >
                <span className={`truncate font-medium text-fg ${phone ? "text-[length:calc(14.5px*var(--pf-text,1))]" : "text-[length:calc(13px*var(--pf-text,1))]"}`}>{h.display.slice(i + 1)}</span>
                {i > 0 && <span className="truncate text-[length:calc(11.5px*var(--pf-text,1))] text-subtle">{h.display.slice(0, i)}</span>}
              </button>
            );
          })}
    </div>
  );
}

/** The files the session read, edited or wrote, newest first. */
function TouchedList(props: { sessionId: string; tick: number; phone: boolean; openPath: string | null; onOpen: (path: string) => void }): React.JSX.Element {
  const [files, setFiles] = useState<TouchedFile[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const request = useRef(0);
  useEffect(() => {
    const mine = ++request.current;
    sessions.files(props.sessionId).then(
      (list) => {
        if (mine !== request.current) return;
        setFiles(list);
        setError(null);
      },
      (e) => mine === request.current && setError(String(e)),
    );
  }, [props.sessionId, props.tick]);
  if (error) return <p className="px-3 py-2 text-[length:calc(12.5px*var(--pf-text,1))] text-danger">{error}</p>;
  if (!files) return <p className="px-4 py-6 text-center text-[length:calc(13px*var(--pf-text,1))] text-subtle">Loading…</p>;
  if (!files.length) {
    return <p className="px-6 py-8 text-center text-[length:calc(13px*var(--pf-text,1))] leading-relaxed text-subtle">Files Claude reads, edits or writes in this session show up here.</p>;
  }
  return (
    <div>
      {files.map((f) => (
        <FileRow key={f.path} file={f} phone={props.phone} current={f.path === props.openPath} onOpen={() => props.onOpen(f.path)} />
      ))}
    </div>
  );
}

function FileRow(props: { file: TouchedFile; phone: boolean; current: boolean; onOpen: () => void }): React.JSX.Element {
  const { file } = props;
  const i = file.display.lastIndexOf("/");
  const [name, dir] = i < 0 ? [file.display, ""] : [file.display.slice(i + 1), file.display.slice(0, i)];
  const label = gitLabel(file.git, file.exists);
  const Icon = file.written ? FilePlus2 : file.edited ? Pencil : Eye;
  const did = [file.written && "written", file.edited && "edited", file.read && "read"].filter(Boolean).join(", ");
  return (
    <button
      type="button"
      data-testid="file-row"
      onClick={props.onOpen}
      title={file.path}
      className={`flex w-full items-center gap-2.5 border-b border-line px-3 text-left hover:bg-raised active:bg-raised ${props.phone ? "py-3" : "py-2"} ${
        props.current ? "bg-raised" : ""
      }`}
    >
      <Icon size={14} strokeWidth={1.8} className="shrink-0 text-subtle" aria-label={did} />
      <span className="min-w-0 flex-1">
        <span className={`block truncate font-medium text-fg ${props.phone ? "text-[length:calc(14.5px*var(--pf-text,1))]" : "text-[length:calc(13px*var(--pf-text,1))]"}`}>{name}</span>
        {dir && <span className="block truncate text-[length:calc(11.5px*var(--pf-text,1))] text-subtle">{dir}</span>}
      </span>
      {label && (
        <span
          data-testid="file-git"
          className={`shrink-0 rounded px-1.5 py-0.5 text-[length:calc(11px*var(--pf-text,1))] font-medium ${
            label === "Deleted" ? "bg-danger-soft text-danger" : label === "New" || label === "Added" ? "bg-ok/15 text-ok" : "bg-accent-soft text-accent"
          }`}
        >
          {label}
        </span>
      )}
    </button>
  );
}
