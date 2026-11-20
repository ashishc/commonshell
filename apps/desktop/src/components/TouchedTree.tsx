import { ChevronRight, File, Folder, FolderOpen, MoreHorizontal } from "lucide-react";
import { useMemo, useState } from "react";
import type { TouchedFile } from "../sessions";

// The files this session touched, as a tree grouped by folder: what the
// agent read, edited or wrote, files named in prompts and tool calls, and
// files made or uploaded here. Never the rest of the folder. Files outside
// the session folder (read there, so viewable but not changeable) are
// grouped at the end. Each file shows git's view of it and a dot for
// unsaved edits.

export function parentOf(path: string): string {
  const i = path.lastIndexOf("/");
  return i <= 0 ? "/" : path.slice(0, i);
}

/** A row: a folder (of touched files) or a touched file. */
export interface TreeItem {
  /** Absolute. */
  path: string;
  dir: boolean;
  name: string;
  /** In the session folder (so it can be changed here). */
  inside: boolean;
  file?: TouchedFile;
}

type Node = { name: string; path: string; inside: boolean; dirs: Map<string, Node>; files: TouchedFile[] };

/** The session folder as the files' paths show it: a file's path less its display path. */
export function rootOf(files: TouchedFile[], cwd: string): string {
  for (const f of files) {
    if (isInside(f) && f.path.endsWith("/" + f.display)) return f.path.slice(0, f.path.length - f.display.length - 1);
  }
  return cwd;
}

/** Inside the session folder: shown relative to it (not `~/…` or `/…`). */
export function isInside(f: TouchedFile): boolean {
  return !f.display.startsWith("/") && !f.display.startsWith("~");
}

/** Git's status in one letter, and how it looks. */
function badge(git: string | null, exists: boolean): { letter: string; className: string; title: string } | null {
  if (!exists) return { letter: "D", className: "text-danger", title: "Deleted" };
  if (!git) return null;
  if (git === "??") return { letter: "U", className: "text-ok", title: "New (not in git yet)" };
  const c = git.trim()[0] ?? "M";
  if (c === "A") return { letter: "A", className: "text-ok", title: "Added" };
  if (c === "D") return { letter: "D", className: "text-danger", title: "Deleted" };
  if (c === "R") return { letter: "R", className: "text-accent-ink", title: "Renamed" };
  return { letter: "M", className: "text-accent-ink", title: "Modified" };
}

/** What the session did with a file, in words. */
export function didWith(f: TouchedFile): string {
  return [f.written && "written", f.edited && "edited", f.read && "read", f.referred && "mentioned"].filter(Boolean).join(", ");
}

function build(files: TouchedFile[], root: string): { inside: Node; outside: Node } {
  const inside: Node = { name: "", path: root, inside: true, dirs: new Map(), files: [] };
  const outside: Node = { name: "Outside the session folder", path: "", inside: false, dirs: new Map(), files: [] };
  for (const f of files) {
    if (!isInside(f)) {
      outside.files.push(f);
      continue;
    }
    const parts = f.display.split("/");
    let node = inside;
    for (const part of parts.slice(0, -1)) {
      let next = node.dirs.get(part);
      if (!next) {
        next = { name: part, path: `${node.path}/${part}`, inside: true, dirs: new Map(), files: [] };
        node.dirs.set(part, next);
      }
      node = next;
    }
    node.files.push(f);
  }
  return { inside, outside };
}

export function TouchedTree(props: {
  files: TouchedFile[];
  root: string;
  phone: boolean;
  openPath: string | null;
  selected: Set<string>;
  drafts: Set<string>;
  /** A folder being dragged over (files from Finder). */
  dropTarget: string | null;
  onOpen: (path: string) => void;
  /** A click on a row (with ⌘ or Ctrl: added to the selection). */
  onSelect: (item: TreeItem, add: boolean) => void;
  onMenu: (item: TreeItem, at: { x: number; y: number }) => void;
}): React.JSX.Element {
  const { phone } = props;
  const [closed, setClosed] = useState<Set<string>>(new Set());
  const tree = useMemo(() => build(props.files, props.root), [props.files, props.root]);
  const toggle = (path: string) =>
    setClosed((cur) => {
      const next = new Set(cur);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });

  const rows: React.JSX.Element[] = [];
  const fileRow = (f: TouchedFile, depth: number, name: string, inside: boolean) => {
    const item: TreeItem = { path: f.path, dir: false, name, inside, file: f };
    rows.push(
      <Row
        key={f.path}
        item={item}
        depth={depth}
        phone={phone}
        open={false}
        current={f.path === props.openPath}
        selected={props.selected.has(f.path)}
        dirty={props.drafts.has(f.path)}
        dropping={false}
        onClick={(add) => {
          props.onSelect(item, add);
          if (!add) props.onOpen(f.path);
        }}
        onMenu={(at) => props.onMenu(item, at)}
      />,
    );
  };
  const walk = (node: Node, depth: number) => {
    const dirs = [...node.dirs.values()].sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
    for (const d of dirs) {
      const item: TreeItem = { path: d.path, dir: true, name: d.name, inside: true };
      const open = !closed.has(d.path);
      rows.push(
        <Row
          key={d.path}
          item={item}
          depth={depth}
          phone={phone}
          open={open}
          current={false}
          selected={props.selected.has(d.path)}
          dirty={false}
          dropping={props.dropTarget === d.path}
          changed={hasChanges(d)}
          onClick={(add) => {
            props.onSelect(item, add);
            if (!add) toggle(d.path);
          }}
          onMenu={(at) => props.onMenu(item, at)}
        />,
      );
      if (open) walk(d, depth + 1);
    }
    const files = [...node.files].sort((a, b) => a.display.localeCompare(b.display, undefined, { numeric: true }));
    for (const f of files) fileRow(f, depth, f.display.slice(f.display.lastIndexOf("/") + 1), true);
  };
  walk(tree.inside, 0);
  if (tree.outside.files.length) {
    const open = !closed.has("#outside");
    rows.push(
      <button
        key="#outside"
        type="button"
        data-testid="tree-outside"
        aria-expanded={open}
        onClick={() => toggle("#outside")}
        className={`mt-1 flex w-full items-center gap-1.5 border-t border-line pr-2 pl-1.5 text-left font-medium text-subtle ${phone ? "min-h-11 text-[length:calc(13.5px*var(--cs-text,1))]" : "h-[26px] text-[length:calc(11.5px*var(--cs-text,1))]"}`}
      >
        <ChevronRight size={phone ? 16 : 13} strokeWidth={2} className={`shrink-0 transition-transform ${open ? "rotate-90" : ""}`} />
        {tree.outside.name} (read only)
      </button>,
    );
    if (open) for (const f of tree.outside.files) fileRow(f, 0, f.display, false);
  }

  return (
    <div
      data-testid="file-tree"
      role="tree"
      data-drop={props.dropTarget === props.root ? "root" : undefined}
      className={`py-1 ${props.dropTarget && props.dropTarget === props.root ? "bg-accent-soft" : ""}`}
    >
      {rows}
    </div>
  );
}

function hasChanges(node: Node): boolean {
  return node.files.some((f) => f.git || !f.exists) || [...node.dirs.values()].some(hasChanges);
}

function Row(props: {
  item: TreeItem;
  depth: number;
  phone: boolean;
  open: boolean;
  current: boolean;
  selected: boolean;
  dirty: boolean;
  dropping: boolean;
  changed?: boolean;
  onClick: (add: boolean) => void;
  onMenu: (at: { x: number; y: number }) => void;
}): React.JSX.Element {
  const { item: e, phone } = props;
  const f = e.file;
  const b = f ? badge(f.git, f.exists) : null;
  const Icon = e.dir ? (props.open ? FolderOpen : Folder) : File;
  const did = f ? didWith(f) : "";
  return (
    <div
      role="treeitem"
      aria-expanded={e.dir ? props.open : undefined}
      aria-selected={props.selected || props.current}
      tabIndex={0}
      data-testid="tree-row"
      data-path={e.path}
      data-dir={e.dir ? "1" : undefined}
      data-name={e.name}
      data-touched={f ? did : undefined}
      title={f ? `${e.path}${did ? ` · ${did} in this session` : ""}` : e.path}
      onClick={(ev) => props.onClick(ev.metaKey || ev.ctrlKey)}
      onKeyDown={(ev) => {
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          props.onClick(false);
        }
      }}
      onContextMenu={(ev) => {
        ev.preventDefault();
        props.onMenu({ x: ev.clientX, y: ev.clientY });
      }}
      style={{ paddingLeft: 6 + props.depth * (phone ? 16 : 14) }}
      className={`group flex cursor-default items-center gap-1.5 pr-1.5 outline-none select-none focus-visible:ring-1 focus-visible:ring-accent ${
        phone ? "min-h-11 text-[length:calc(15px*var(--cs-text,1))]" : "h-[26px] text-[length:calc(13px*var(--cs-text,1))]"
      } ${props.dropping ? "bg-accent-soft" : props.current ? "bg-raised" : props.selected ? "bg-accent-soft" : "hover:bg-raised"}`}
    >
      <ChevronRight
        size={phone ? 16 : 13}
        strokeWidth={2}
        className={`shrink-0 text-subtle transition-transform ${e.dir ? "" : "invisible"} ${props.open ? "rotate-90" : ""}`}
      />
      <Icon size={phone ? 17 : 14} strokeWidth={1.7} className={`shrink-0 ${e.dir ? "text-accent-ink" : "text-subtle"}`} />
      <span className={`min-w-0 flex-1 truncate ${b?.letter === "D" ? "line-through" : ""} ${b ? b.className : "text-fg"}`}>{e.name}</span>
      {props.dirty && <span data-testid="tree-dirty" aria-label="Unsaved changes" className="size-1.5 shrink-0 rounded-full bg-accent" />}
      {e.dir && props.changed && <span aria-label="Has changes" className="size-1.5 shrink-0 rounded-full bg-accent/70" />}
      {b && (
        <span data-testid="tree-git" title={b.title} className={`w-3 shrink-0 text-center text-[length:calc(11px*var(--cs-text,1))] font-semibold ${b.className}`}>
          {b.letter}
        </span>
      )}
      <button
        type="button"
        aria-label={`Actions for ${e.name}`}
        data-testid="tree-row-menu"
        onClick={(ev) => {
          ev.stopPropagation();
          const r = ev.currentTarget.getBoundingClientRect();
          props.onMenu({ x: r.left, y: r.bottom + 2 });
        }}
        className={`grid shrink-0 place-items-center rounded text-dim hover:bg-line hover:text-fg ${
          phone ? "size-9" : "size-5 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"
        }`}
      >
        <MoreHorizontal size={phone ? 18 : 14} strokeWidth={1.8} />
      </button>
    </div>
  );
}
