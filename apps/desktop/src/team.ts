// Team settings, members and the team library (desktop only). Mirrors
// crates/cs-library/src/api.rs; keep in sync. Calls go through the `team` IPC command.

import { sessionsAvailable } from "./sessions";

export const teamAvailable = sessionsAvailable;

/** Secrets come back only as whether they are set. */
export type Secret = { set: boolean };

export interface TeamSettings {
  CS_TEAM_ID: string;
  CS_USER_ID: string;
  CS_MEMORY_WORKER_URL: string;
  CS_MEMORY_TOKEN: Secret;
  LLM_PROVIDER: string;
  LLM_MODEL: string;
  LLM_API_KEY: Secret;
  LLM_BASE_URL: string;
}

export interface Member {
  user: string;
  role: "admin" | "member";
  added_by: string;
  added_at: string;
}

export interface Collection {
  id: string;
  title: string;
  author: string;
  updated_at: string;
  files: number;
  bytes: number;
  source: string | null;
  /** Local changes not uploaded yet. */
  pending: boolean;
}

export interface Hit {
  collection: string;
  path: string;
  start_line: number;
  end_line: number;
  snippet: string;
  score: number;
}

async function call<T>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>("team", { name, args });
}

type SettingsResult = { settings: TeamSettings; env_file: string };

export const team = {
  get: () => call<SettingsResult>("team_get"),
  /** Plain values replace stored ones; a blank secret keeps the stored secret. */
  set: (values: Record<string, string>) => call<SettingsResult>("team_set", { values }),
  whoami: () => call<{ team: string; user: string; role: "admin" | "member" }>("team_whoami"),
  members: () => call<{ team: string; members: Member[] }>("team_members").then((r) => r.members),
  /** Admins only. The token is returned once. */
  addMember: (user: string, admin: boolean) =>
    call<{ user: string; role: string; token: string; replaced: boolean }>("team_member_add", { user, admin }),
  removeMember: (user: string) => call<object>("team_member_remove", { user }),
};

export const library = {
  list: () => call<{ collections: Collection[]; chunks: number }>("library_list"),
  /** Indexes the folder and uploads it (queued if offline). */
  /** Indexes the folder; it is shared with `team` (or your only team) on the next sync. */
  add: (path: string, id?: string, title?: string, team?: string) =>
    call<{ added: { collection: string; files: number; skipped: string[] }; pushed: unknown }>("library_add", {
      path,
      id: id || null,
      title: title || null,
      team: team || null,
    }),
  sync: () => call<{ pushed: unknown; synced: { collections_updated: string[]; errors: string[] } }>("library_sync"),
  search: (query: string, limit = 10) => call<{ hits: Hit[] }>("library_search", { query, limit }).then((r) => r.hits),
  remove: (id: string) => call<object>("library_remove", { id }),
};
