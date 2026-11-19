// Unsaved edits in the file editor, kept per file (in this window's local
// storage) until they're saved or thrown away: switching files, closing the
// panel, a restart or a dropped phone link loses nothing. Each draft keeps
// the version of the file it was based on, so a draft over a file that has
// changed since is noticed before it's saved.

export interface Draft {
  text: string;
  /** The file's version when editing started (null: a file that didn't exist). */
  base: string | null;
  /** Milliseconds since 1970. */
  at: number;
}

const PREFIX = "cs.fileDraft:";
/** Larger drafts stay in memory only (local storage holds a few MB in all). */
const MAX_STORED = 1024 * 1024;

const memory = new Map<string, Draft>();
const listeners = new Set<() => void>();

function stored(path: string): Draft | null {
  try {
    const raw = localStorage.getItem(PREFIX + path);
    return raw ? (JSON.parse(raw) as Draft) : null;
  } catch {
    return null;
  }
}

export function getDraft(path: string): Draft | null {
  return memory.get(path) ?? stored(path);
}

export function setDraft(path: string, draft: Draft): void {
  memory.set(path, draft);
  try {
    if (draft.text.length <= MAX_STORED) localStorage.setItem(PREFIX + path, JSON.stringify(draft));
    else localStorage.removeItem(PREFIX + path);
  } catch {
    // Storage full: kept in memory for this run.
  }
  listeners.forEach((l) => l());
}

export function dropDraft(path: string): void {
  const had = memory.delete(path) || stored(path) !== null;
  try {
    localStorage.removeItem(PREFIX + path);
  } catch {
    /* nothing stored */
  }
  if (had) listeners.forEach((l) => l());
}

/** Paths with unsaved edits. */
export function draftPaths(): Set<string> {
  const paths = new Set(memory.keys());
  try {
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i);
      if (key?.startsWith(PREFIX)) paths.add(key.slice(PREFIX.length));
    }
  } catch {
    /* none stored */
  }
  return paths;
}

/** A file or folder was renamed: its drafts (and those inside it) move with it. */
export function moveDrafts(from: string, to: string): void {
  for (const path of draftPaths()) {
    if (path !== from && !path.startsWith(from + "/")) continue;
    const draft = getDraft(path);
    dropDraft(path);
    if (draft) setDraft(to + path.slice(from.length), draft);
  }
}

/** A file or folder was deleted: so are its drafts. */
export function dropDraftsUnder(path: string): void {
  for (const p of draftPaths()) if (p === path || p.startsWith(path + "/")) dropDraft(p);
}

export function onDrafts(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}
