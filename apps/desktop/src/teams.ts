// Teams: learnings shared with teammates peer to peer (desktop only).
// Mirrors crates/cs-team/src/api.rs; keep in sync. Calls go through the `api` IPC command.

export type Role = "admin" | "member";

export interface TeamMember {
  id: string;
  name: string;
  role: Role;
  this_device: boolean;
  /** RFC 3339. */
  joined_at: string;
  last_sync_at: string | null;
  last_error: string | null;
}

export interface Team {
  id: string;
  name: string;
  /** This device's role; null once it left or was removed. */
  role: Role | null;
  members: TeamMember[];
  /** Encrypted backup from this Mac, when on. */
  backup: TeamBackup | null;
}

export interface TeamBackup {
  dir: string;
  /** RFC 3339. */
  last_at: string | null;
  last_error: string | null;
}

export interface TeamInvite {
  link: string;
  svg: string;
  expires_at: string;
  role: Role;
}

export interface TeamSyncResult {
  team: string;
  peer: string;
  ok: boolean;
  error?: string;
  report?: {
    peer: string;
    entries: number;
    received: number;
    sent: number;
    /** Library collections taken (new or changed). */
    collections: number;
    /** The library exchange failed; the learnings still synced. */
    library_error?: string;
  };
}

async function call<T>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>("api", { name, args });
}

export const teams = {
  list: () => call<{ id: string; teams: Team[]; auto_share: boolean }>("teams_list"),
  create: (name: string, memberName: string) =>
    call<{ team: Team }>("teams_create", { name, member_name: memberName }).then((r) => r.team),
  /** Admins only. Works once, for 7 days. */
  invite: (team: string, role: Role) => call<TeamInvite>("teams_invite", { team, role }),
  join: (link: string, memberName: string) =>
    call<{ team: Team }>("teams_join", { link, member_name: memberName }).then((r) => r.team),
  remove: (team: string, member: string) => call<{ team: Team }>("teams_remove", { team, member }).then((r) => r.team),
  setRole: (team: string, member: string, role: Role) =>
    call<{ team: Team }>("teams_role", { team, member, role }).then((r) => r.team),
  leave: (team: string) => call<{ team: Team }>("teams_leave", { team }).then((r) => r.team),
  /** Delete this device's copy of a team it is no longer in. */
  forget: (team: string) => call<object>("teams_forget", { team }),
  /** Back up to `dir` from now on (null turns it off); writes a snapshot at once. */
  backupSet: (team: string, dir: string | null) =>
    call<{ team: Team }>("teams_backup_set", { team, dir }).then((r) => r.team),
  backupNow: (team: string) => call<{ file: string | null; team: Team }>("teams_backup_now", { team }),
  recoveryKey: (team: string) => call<{ key: string }>("teams_recovery_key", { team }).then((r) => r.key),
  restore: (path: string, key: string, memberName: string) =>
    call<{ team: Team; report: { new_team: boolean; learnings: number } }>("teams_restore", {
      path,
      key,
      member_name: memberName,
    }),
  /** How many learnings automatic sharing would send this team now. */
  shareable: (team: string) => call<{ count: number }>("teams_shareable", { team }).then((r) => r.count),
  /** Share what is learned on projects by itself, with every team this device is in. */
  setAutoShare: (on: boolean) => call<{ auto_share: boolean }>("teams_auto_share", { on }),
  sync: (team?: string) =>
    call<{ results: TeamSyncResult[] }>("teams_sync", team ? { team } : {}).then((r) => r.results),
};
