import { Check, Copy, FolderPlus, LogOut, RefreshCw, Search, Trash2, UserPlus, Users } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { computer, timeAgo } from "../format";
import { library, teamAvailable, type Collection, type Hit } from "../team";
import { teams, type Role, type Team, type TeamInvite, type TeamMember } from "../teams";
import { Card, Row, RowSwitch, inputClass } from "./SettingsPanel";

const buttonClass =
  "flex shrink-0 items-center gap-1.5 rounded-lg bg-ink px-3 py-1.5 text-[length:calc(13px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90 disabled:opacity-40";
const quietButtonClass =
  "flex shrink-0 items-center gap-1.5 rounded-lg px-2.5 py-1 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-dim hover:bg-raised hover:text-fg disabled:opacity-50";

// The shared input style is wide; role pickers are narrow. A function, not a
// constant: SettingsPanel imports this module, so `inputClass` isn't defined
// yet while this one loads.
const roleSelectClass = () => `${inputClass.replace("w-72 ", "")} w-28`;

/** An error as a sentence (Rust errors start lower case). */
function message(e: unknown): string {
  const text = String(e);
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** How often the panel refreshes, to show members who joined and sync status. */
const REFRESH_MS = 10_000;

/** The teams, members, library and sync. On a phone (`phone`) the actions that
 * take a path on the Mac (backup folder, restore, library add) are left out. */
export function TeamPanel(props: { phone?: boolean }): React.JSX.Element | null {
  if (!teamAvailable) return null;
  return <Teams phone={props.phone} />;
}

function Teams(props: { phone?: boolean }): React.JSX.Element {
  const [list, setList] = useState<Team[] | null>(null);
  const [autoShare, setAutoShare] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);

  const load = useCallback(async () => {
    try {
      const now = await teams.list();
      setList(now.teams);
      setAutoShare(now.auto_share);
      setError(null);
    } catch (e) {
      setError(message(e));
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = setInterval(() => void load(), REFRESH_MS);
    return () => clearInterval(timer);
  }, [load]);

  if (!list) {
    return (
      <Card title="Team">
        <p className={`px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] ${error ? "text-danger" : "text-dim"}`}>{error ?? "Loading…"}</p>
      </Card>
    );
  }

  // The name you used before is the likely one for the next team.
  const myName = list.flatMap((t) => t.members).find((m) => m.this_device)?.name ?? "";

  return (
    <div data-testid="teams" className="flex flex-col gap-7">
      {list.map((t) => (
        <TeamCard key={t.id} team={t} onChange={load} phone={props.phone} />
      ))}
      {!props.phone && list.some((t) => t.role !== null) && (
        <SharingCard teams={list.filter((t) => t.role !== null)} on={autoShare} onChange={load} />
      )}
      {list.some((t) => t.role !== null) && (
        <LibraryCard teams={list.filter((t) => t.role !== null)} phone={props.phone} />
      )}
      {list.length === 0 || adding ? (
        <StartCard
          phone={props.phone}
          first={list.length === 0}
          defaultName={myName}
          onDone={() => {
            setAdding(false);
            void load();
          }}
          onCancel={() => setAdding(false)}
        />
      ) : (
        <button
          type="button"
          data-testid="team-another"
          onClick={() => setAdding(true)}
          className={`${quietButtonClass} self-start`}
        >
          <Users size={14} /> Create or join another team
        </button>
      )}
    </div>
  );
}

/** Create a team, or join one with an invite link. */
function StartCard(props: {
  phone?: boolean;
  first: boolean;
  defaultName: string;
  onDone: () => void;
  onCancel: () => void;
}): React.JSX.Element {
  const [memberName, setMemberName] = useState(props.defaultName);
  const [teamName, setTeamName] = useState("");
  const [link, setLink] = useState("");
  const [restorePath, setRestorePath] = useState("");
  const [restoreKey, setRestoreKey] = useState("");
  const [busy, setBusy] = useState<"create" | "join" | "restore" | null>(null);
  const [error, setError] = useState<string | null>(null);

  const run = async (what: "create" | "join" | "restore") => {
    if (!memberName.trim()) {
      setError("Add your name first: it's how your teammates see you.");
      return;
    }
    setBusy(what);
    setError(null);
    try {
      if (what === "create") await teams.create(teamName.trim(), memberName.trim());
      else if (what === "join") await teams.join(link.trim(), memberName.trim());
      else await teams.restore(restorePath.trim(), restoreKey.trim(), memberName.trim());
      props.onDone();
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Card title={props.first ? "Team" : "Another team"}>
      <p className="px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
        Share what Claude learns with your teammates. Learnings are end-to-end encrypted between your devices, so no
        server can read them. No account.
      </p>
      <Row label="Your name" hint="How your teammates see you." htmlFor="team-member-name">
        <input
          id="team-member-name"
          data-testid="team-member-name"
          placeholder="e.g. Priya"
          value={memberName}
          onChange={(e) => setMemberName(e.target.value)}
          className={inputClass}
        />
      </Row>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void run("create");
        }}
        className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3"
      >
        <div className="min-w-0">
          <label htmlFor="team-new-name" className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
            Create a team
          </label>
          <p className="mt-0.5 text-[length:calc(12px*var(--cs-text,1))] text-dim">You'll be its admin, and can invite people.</p>
        </div>
        <div className="flex w-72 max-w-full gap-2">
          <input
            id="team-new-name"
            data-testid="team-new-name"
            placeholder="Team name"
            value={teamName}
            onChange={(e) => setTeamName(e.target.value)}
            className={`${inputClass} min-w-0 flex-1`}
          />
          <button
            type="submit"
            data-testid="team-create"
            disabled={busy !== null || !teamName.trim()}
            className={buttonClass}
          >
            {busy === "create" ? "Creating…" : "Create"}
          </button>
        </div>
      </form>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void run("join");
        }}
        className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3"
      >
        <div className="min-w-0">
          <label htmlFor="team-link" className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
            Join a team
          </label>
          <p className="mt-0.5 text-[length:calc(12px*var(--cs-text,1))] text-dim">Paste the invite link a team admin sent you.</p>
        </div>
        <div className="flex w-72 max-w-full gap-2">
          <input
            id="team-link"
            data-testid="team-link"
            placeholder="cs://team/…"
            value={link}
            onChange={(e) => setLink(e.target.value)}
            className={`${inputClass} min-w-0 flex-1 font-mono`}
          />
          <button
            type="submit"
            data-testid="team-join"
            disabled={busy !== null || !link.trim()}
            className={buttonClass}
          >
            {busy === "join" ? "Joining…" : "Join"}
          </button>
        </div>
      </form>
{!props.phone && (
      <details className="px-4 py-3">
        <summary data-testid="team-restore-open" className="cursor-default text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-dim">
          Restore from a backup
        </summary>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void run("restore");
          }}
          className="mt-3 flex flex-col gap-2"
        >
          <p className="text-[length:calc(12px*var(--cs-text,1))] text-dim">
            Lost every computer in the team? Point at the backup folder and paste the recovery key.
          </p>
          <input
            data-testid="team-restore-path"
            aria-label="Backup folder"
            placeholder="Backup folder, e.g. ~/Library/Mobile Documents/com~apple~CloudDocs"
            value={restorePath}
            onChange={(e) => setRestorePath(e.target.value)}
            className={`${inputClass} w-full font-mono`}
          />
          <div className="flex gap-2">
            <input
              data-testid="team-restore-key"
              aria-label="Recovery key"
              placeholder="cskey1.…"
              value={restoreKey}
              onChange={(e) => setRestoreKey(e.target.value)}
              className={`${inputClass} min-w-0 flex-1 font-mono`}
            />
            <button
              type="submit"
              data-testid="team-restore"
              disabled={busy !== null || !restorePath.trim() || !restoreKey.trim()}
              className={buttonClass}
            >
              {busy === "restore" ? "Restoring…" : "Restore"}
            </button>
          </div>
        </form>
      </details>
)}
      {(error || !props.first) && (
        <div className="flex items-center justify-end gap-3 px-4 py-2.5">
          {error && (
            <p data-testid="team-error" className="mr-auto text-[length:calc(12.5px*var(--cs-text,1))] text-danger">
              {error}
            </p>
          )}
          {!props.first && (
            <button type="button" onClick={props.onCancel} className={quietButtonClass}>
              Cancel
            </button>
          )}
        </div>
      )}
    </Card>
  );
}

/** Automatic sharing: off until the person turns it on here, told how many learnings go. */
function SharingCard(props: { teams: Team[]; on: boolean; onChange: () => Promise<void> }): React.JSX.Element {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const change = async (on: boolean) => {
    setBusy(true);
    setError(null);
    try {
      if (on) {
        const counts = await Promise.all(props.teams.map((t) => teams.shareable(t.id)));
        const now = props.teams.map((t, i) => `${counts[i]} with ${t.name}`).join(", ");
        const ok = window.confirm(
          `Share everything learned on your projects? Learnings already on this ${computer} go too (${now}), then new ones as they are recorded. What is shared can't be taken back.`,
        );
        if (!ok) return;
      }
      await teams.setAutoShare(on);
      await props.onChange();
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Card title="Sharing">
      <Row
        label="Share project learnings automatically"
        hint="Off: only learnings you ask an agent to share go to your team. On: everything learned on projects goes, old learnings included, and can't be taken back. Personal tasks stay on this device."
        htmlFor="team-auto-share"
      >
        <RowSwitch id="team-auto-share" on={props.on} disabled={busy} onChange={(on) => void change(on)} />
      </Row>
      {error && <p className="px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] text-danger">{error}</p>}
    </Card>
  );
}

function TeamCard({
  team,
  onChange,
  phone,
}: {
  team: Team;
  onChange: () => Promise<void>;
  phone?: boolean;
}): React.JSX.Element {
  const [invite, setInvite] = useState<TeamInvite | null>(null);
  const [inviteRole, setInviteRole] = useState<Role>("member");
  const [busy, setBusy] = useState(false);
  /** An invite link is being made (other actions only disable the button). */
  const [inviting, setInviting] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [notice, setNotice] = useState<{ text: string; error: boolean } | null>(null);
  const [copied, setCopied] = useState(false);
  const isAdmin = team.role === "admin";
  const others = team.members.filter((m) => !m.this_device).length;

  // Run a change, then reload the team; errors show in the card.
  const act = async (fn: () => Promise<unknown>, done?: string) => {
    setBusy(true);
    setNotice(null);
    try {
      await fn();
      if (done) setNotice({ text: done, error: false });
      await onChange();
    } catch (e) {
      setNotice({ text: message(e), error: true });
    } finally {
      setBusy(false);
    }
  };

  const sync = async () => {
    setSyncing(true);
    setNotice(null);
    try {
      const results = await teams.sync(team.id);
      const failed = results.filter((r) => !r.ok);
      const received = results.reduce((n, r) => n + (r.report?.received ?? 0), 0);
      setNotice(
        results.length === 0
          ? { text: "No teammates yet. Invite someone to start sharing.", error: false }
          : failed.length === results.length
            ? { text: "Couldn't reach any teammate. They sync when you're both online.", error: true }
            : { text: `Synced · ${received} new learning${received === 1 ? "" : "s"}`, error: false },
      );
      await onChange();
    } catch (e) {
      setNotice({ text: message(e), error: true });
    } finally {
      setSyncing(false);
    }
  };

  const copy = async () => {
    if (!invite) return;
    await navigator.clipboard.writeText(invite.link);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };

  if (team.role === null) {
    return (
      <Card title={team.name}>
        <div data-testid="team-removed" className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
          <p className="text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
            You're no longer in this team. You keep the learnings you already had.
          </p>
          <button
            type="button"
            data-testid="team-forget"
            onClick={() => void act(() => teams.forget(team.id))}
            disabled={busy}
            className={quietButtonClass}
          >
            <Trash2 size={14} /> Remove from this {computer}
          </button>
        </div>
      </Card>
    );
  }

  return (
    <Card title={team.name}>
      <div data-testid="team" data-team={team.name} className="flex items-center justify-between gap-3 px-4 py-2.5">
        <span className="text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
          {team.members.length} member{team.members.length === 1 ? "" : "s"} · you're{" "}
          {isAdmin ? "an admin" : "a member"}
        </span>
        <button
          type="button"
          data-testid="team-sync"
          onClick={() => void sync()}
          disabled={syncing || others === 0}
          className={quietButtonClass}
        >
          <RefreshCw size={14} className={syncing ? "animate-spin" : ""} />
          Sync now
        </button>
      </div>

      {isAdmin && !invite && (
        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3">
          <div className="min-w-0">
            <label htmlFor={`invite-role-${team.id}`} className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
              Invite a teammate
            </label>
            <p className="mt-0.5 text-[length:calc(12px*var(--cs-text,1))] text-dim">Admins can invite and remove people. Teammates get only the learnings you choose to share.</p>
          </div>
          <div className="flex gap-2">
            <select
              id={`invite-role-${team.id}`}
              data-testid="team-invite-role"
              value={inviteRole}
              onChange={(e) => setInviteRole(e.target.value as Role)}
              className={roleSelectClass()}
            >
              <option value="member">Member</option>
              <option value="admin">Admin</option>
            </select>
            <button
              type="button"
              data-testid="team-invite"
              disabled={busy}
              onClick={() => {
                setInviting(true);
                void act(async () => setInvite(await teams.invite(team.id, inviteRole))).finally(() => setInviting(false));
              }}
              className={buttonClass}
            >
              <UserPlus size={14} /> {inviting ? "Creating…" : "Invite link"}
            </button>
          </div>
        </div>
      )}

      {invite && (
        <div data-testid="team-invite-link" className="flex flex-wrap items-center gap-5 px-4 py-4">
          {/* The QR is black on white in both themes so any camera reads it. */}
          <div
            className="size-40 shrink-0 overflow-hidden rounded-xl bg-white p-2 [&_svg]:size-full"
            dangerouslySetInnerHTML={{ __html: invite.svg }}
          />
          <div className="flex min-w-0 flex-1 flex-col gap-2">
            <p className="text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
              Send this link to your teammate{invite.role === "admin" ? " (they'll join as an admin)" : ""}
            </p>
            <div className="flex gap-2">
              <input
                readOnly
                data-testid="team-invite-text"
                value={invite.link}
                onFocus={(e) => e.target.select()}
                className={`${inputClass} min-w-0 flex-1 font-mono text-[length:calc(12px*var(--cs-text,1))]`}
              />
              <button type="button" data-testid="team-invite-copy" onClick={() => void copy()} className={buttonClass}>
                {copied ? <Check size={14} /> : <Copy size={14} />} {copied ? "Copied" : "Copy"}
              </button>
            </div>
            <p className="text-[length:calc(12px*var(--cs-text,1))] text-subtle">
              They paste it in Settings → Team. It works once, for 7 days, while you or a teammate is online.
            </p>
            <button type="button" onClick={() => setInvite(null)} className={`${quietButtonClass} self-start`}>
              Done
            </button>
          </div>
        </div>
      )}

      {team.members.map((m) => (
        <MemberRow
          key={m.id}
          member={m}
          canManage={isAdmin && !m.this_device}
          busy={busy}
          onRole={(role) => void act(() => teams.setRole(team.id, m.id, role))}
          onRemove={() => {
            if (window.confirm(`Remove ${m.name} from ${team.name}? They keep the learnings they already have.`)) {
              void act(() => teams.remove(team.id, m.id), `Removed ${m.name}.`);
            }
          }}
        />
      ))}

      {!phone && <BackupSection team={team} busy={busy} act={act} />}

      <div className="flex min-h-11 items-center justify-end gap-3 px-4 py-2.5">
        {notice && (
          <p data-testid="team-notice" className={`mr-auto text-[length:calc(12.5px*var(--cs-text,1))] ${notice.error ? "text-danger" : "text-dim"}`}>
            {notice.text}
          </p>
        )}
        <button
          type="button"
          data-testid="team-leave"
          disabled={busy}
          onClick={() => {
            if (window.confirm(`Leave ${team.name}? You keep the learnings you already have.`)) {
              void act(() => teams.leave(team.id));
            }
          }}
          className={`${quietButtonClass} hover:text-danger`}
        >
          <LogOut size={14} /> Leave team
        </button>
      </div>
    </Card>
  );
}

/** Encrypted backup of the team from this Mac, and the recovery key. */
function BackupSection(props: {
  team: Team;
  busy: boolean;
  act: (fn: () => Promise<unknown>, done?: string) => Promise<void>;
}): React.JSX.Element {
  const { team, busy, act } = props;
  const [dir, setDir] = useState("");
  const [key, setKey] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const b = team.backup;

  const copy = async () => {
    if (!key) return;
    await navigator.clipboard.writeText(key);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };

  return (
    <div data-testid="team-backup" className="flex flex-col gap-2 px-4 py-3">
      <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2">
        <div className="min-w-0">
          <p className="text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">Backup</p>
          <p data-testid="team-backup-status" className="mt-0.5 text-[length:calc(12px*var(--cs-text,1))] text-dim">
            {!b
              ? `Off. Back up to a folder your cloud drive syncs; it's encrypted on this ${computer} first.`
              : b.last_error
                ? `Last backup failed: ${b.last_error}`
                : `To ${b.dir}${b.last_at ? ` · last ${timeAgo(Date.parse(b.last_at) / 1000)}` : ""}`}
          </p>
        </div>
        {b && (
          <div className="flex gap-1">
            <button
              type="button"
              data-testid="team-backup-now"
              disabled={busy}
              onClick={() => void act(() => teams.backupNow(team.id), "Backed up.")}
              className={quietButtonClass}
            >
              Back up now
            </button>
            <button
              type="button"
              data-testid="team-backup-off"
              disabled={busy}
              onClick={() => void act(() => teams.backupSet(team.id, null), `Backup is off on this ${computer}.`)}
              className={quietButtonClass}
            >
              Turn off
            </button>
          </div>
        )}
      </div>
      {!b && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void act(() => teams.backupSet(team.id, dir.trim()), "Backup is on.");
          }}
          className="flex gap-2"
        >
          <input
            data-testid="team-backup-dir"
            aria-label="Backup folder"
            placeholder="~/Library/Mobile Documents/com~apple~CloudDocs"
            value={dir}
            onChange={(e) => setDir(e.target.value)}
            className={`${inputClass} min-w-0 flex-1 font-mono`}
          />
          <button type="submit" data-testid="team-backup-on" disabled={busy || !dir.trim()} className={buttonClass}>
            Turn on
          </button>
        </form>
      )}
      {key ? (
        <div
          data-testid="team-recovery-key"
          className="flex flex-col gap-2 rounded-lg border border-line bg-canvas p-3"
        >
          <p className="text-[length:calc(12px*var(--cs-text,1))] text-dim">
            Recovery key. Keep it somewhere safe, apart from the backup: with both, anyone can read the team's
            learnings. It changes when someone leaves or is removed.
          </p>
          <div className="flex gap-2">
            <input
              readOnly
              data-testid="team-recovery-key-text"
              value={key}
              onFocus={(e) => e.target.select()}
              className={`${inputClass} min-w-0 flex-1 font-mono text-[length:calc(12px*var(--cs-text,1))]`}
            />
            <button type="button" onClick={() => void copy()} className={buttonClass}>
              {copied ? <Check size={14} /> : <Copy size={14} />} {copied ? "Copied" : "Copy"}
            </button>
          </div>
        </div>
      ) : (
        <button
          type="button"
          data-testid="team-recovery-show"
          disabled={busy}
          onClick={() => void act(async () => setKey(await teams.recoveryKey(team.id)))}
          className={`${quietButtonClass} self-start`}
        >
          Show recovery key
        </button>
      )}
    </div>
  );
}

function MemberRow(props: {
  member: TeamMember;
  canManage: boolean;
  busy: boolean;
  onRole: (role: Role) => void;
  onRemove: () => void;
}): React.JSX.Element {
  const m = props.member;
  const status = m.this_device
    ? `This ${computer}`
    : m.last_error
      ? "Not reachable right now"
      : m.last_sync_at
        ? `Synced ${timeAgo(Date.parse(m.last_sync_at) / 1000)}`
        : "Not synced yet";
  return (
    <div data-testid="team-member" data-member={m.name} className="flex items-center gap-3 px-4 py-2.5">
      <div className="min-w-0 flex-1">
        <p className="truncate text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
          {m.name}
          {m.this_device && <span className="font-normal text-subtle"> (you)</span>}
        </p>
        <p className="text-[length:calc(12px*var(--cs-text,1))] text-dim" title={m.last_error ?? undefined}>
          {status}
        </p>
      </div>
      {props.canManage ? (
        <>
          <select
            aria-label={`${m.name}'s role`}
            data-testid="team-role"
            value={m.role}
            disabled={props.busy}
            onChange={(e) => props.onRole(e.target.value as Role)}
            className={roleSelectClass()}
          >
            <option value="member">Member</option>
            <option value="admin">Admin</option>
          </select>
          <button
            type="button"
            data-testid="team-remove"
            aria-label={`Remove ${m.name}`}
            disabled={props.busy}
            onClick={props.onRemove}
            className="grid size-7 shrink-0 place-items-center rounded-md text-dim hover:bg-raised hover:text-danger"
          >
            <Trash2 size={14} />
          </button>
        </>
      ) : (
        <span
          data-testid="team-role-label"
          className="rounded-md bg-raised px-2 py-0.5 text-[length:calc(11.5px*var(--cs-text,1))] font-medium text-dim"
        >
          {m.role === "admin" ? "Admin" : "Member"}
        </span>
      )}
    </div>
  );
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** The team library: files and codebases shared with your teams, searchable here. */
function LibraryCard({ teams: mine, phone }: { teams: Team[]; phone?: boolean }): React.JSX.Element {
  const [collections, setCollections] = useState<Collection[]>([]);
  const [chunks, setChunks] = useState(0);
  const [status, setStatus] = useState<{ text: string; error: boolean } | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [adding, setAdding] = useState(false);
  const [path, setPath] = useState("");
  const [id, setId] = useState("");
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<Hit[] | null>(null);
  const [team, setTeam] = useState(mine[0]?.id ?? "");

  const reload = useCallback(async () => {
    try {
      const r = await library.list();
      setCollections(r.collections);
      setChunks(r.chunks);
    } catch (e) {
      setStatus({ text: String(e), error: true });
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  const sync = async () => {
    setSyncing(true);
    setStatus(null);
    try {
      // The library syncs with teammates along with everything else.
      const results = await teams.sync();
      const failed = results.filter((r) => !r.ok || r.report?.library_error);
      const updated = results.reduce((n, r) => n + (r.report?.collections ?? 0), 0);
      setStatus(
        results.length > 0 && failed.length === results.length
          ? { text: "Couldn't reach any teammate. The library syncs when you're both online.", error: true }
          : { text: `Synced · ${updated} collection${updated === 1 ? "" : "s"} updated`, error: false },
      );
      await reload();
    } catch (e) {
      setStatus({ text: String(e), error: true });
    } finally {
      setSyncing(false);
    }
  };

  const add = async () => {
    if (!path.trim()) return;
    setAdding(true);
    setStatus(null);
    try {
      const { added } = await library.add(path.trim(), id.trim() || undefined, undefined, team || undefined);
      const skipped = added.skipped.length ? ` (${added.skipped.length} skipped)` : "";
      setStatus({ text: `Added ${added.collection}: ${added.files} files${skipped}`, error: false });
      setPath("");
      setId("");
      await reload();
    } catch (e) {
      setStatus({ text: String(e), error: true });
    } finally {
      setAdding(false);
    }
  };

  const search = async () => {
    if (!query.trim()) {
      setHits(null);
      return;
    }
    try {
      setHits(await library.search(query.trim(), 8));
    } catch (e) {
      setStatus({ text: String(e), error: true });
    }
  };

  const remove = async (c: Collection) => {
    if (!window.confirm(`Remove ${c.title} from the team library?`)) return;
    try {
      await library.remove(c.id);
      setHits((prev) => prev?.filter((h) => h.collection !== c.id) ?? null);
      await reload();
    } catch (e) {
      setStatus({ text: String(e), error: true });
    }
  };

  return (
    <Card title="Team library">
      <div className="flex items-center justify-between gap-3 px-4 py-2.5">
        <span className="text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
          {collections.length} collections · {chunks} searchable chunks
        </span>
        <button
          type="button"
          data-testid="library-sync"
          onClick={() => void sync()}
          disabled={syncing}
          className="flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-dim hover:bg-raised hover:text-fg disabled:opacity-50"
        >
          <RefreshCw size={14} className={syncing ? "animate-spin" : ""} />
          Sync
        </button>
      </div>

{!phone && (
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void add();
        }}
        className="flex flex-wrap items-center gap-2 px-4 py-2.5"
      >
        <input
          data-testid="library-path"
          aria-label="Folder or file to add"
          placeholder="~/code/my-project"
          value={path}
          onChange={(e) => setPath(e.target.value)}
          className={`${inputClass} min-w-0 flex-1 font-mono`}
        />
        {mine.length > 1 && (
          <select
            data-testid="library-team"
            aria-label="Team to share with"
            value={team}
            onChange={(e) => setTeam(e.target.value)}
            className={roleSelectClass()}
          >
            {mine.map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
        )}
        <input
          data-testid="library-id"
          aria-label="Collection id"
          placeholder="id (optional)"
          value={id}
          onChange={(e) => setId(e.target.value)}
          className={`${inputClass} w-40 font-mono`}
        />
        <button type="submit" data-testid="library-add" disabled={adding || !path.trim()} className={buttonClass}>
          <FolderPlus size={14} />
          {adding ? "Indexing…" : "Add"}
        </button>
      </form>
)}

      {status && (
        <p
          data-testid="library-status"
          className={`px-4 py-2 text-[length:calc(12.5px*var(--cs-text,1))] ${status.error ? "text-danger" : "text-dim"}`}
        >
          {status.text}
        </p>
      )}

      <div className="px-4 py-2.5">
        <div className="relative">
          <Search size={14} className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-subtle" />
          <input
            data-testid="library-search"
            aria-label="Search the team library"
            placeholder="Search the team library"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && void search()}
            className={`${inputClass} w-full pl-8`}
          />
        </div>
        {hits && hits.length === 0 && <p className="mt-2 text-[length:calc(12.5px*var(--cs-text,1))] text-dim">No matches.</p>}
        {hits?.map((h, i) => (
          <div key={`${h.collection}/${h.path}:${h.start_line}`} data-testid={`library-hit-${i}`} className="mt-2.5">
            <div className="font-mono text-[length:calc(12.5px*var(--cs-text,1))] text-fg">
              {h.collection}/{h.path}
              {h.start_line > 0 && <span className="text-subtle">{`:${h.start_line}-${h.end_line}`}</span>}
            </div>
            {h.snippet && (
              <pre className="mt-1 max-h-20 overflow-hidden text-[length:calc(11.5px*var(--cs-text,1))] whitespace-pre-wrap text-dim">
                {h.snippet.split("\n").slice(0, 3).join("\n")}
              </pre>
            )}
          </div>
        ))}
      </div>

      {collections.map((c) => (
        <div
          key={c.id}
          data-testid={`collection-${c.id}`}
          className="flex items-center justify-between gap-3 px-4 py-2.5"
        >
          <div className="min-w-0">
            <div className="flex items-baseline gap-2">
              <span className="truncate text-[length:calc(13px*var(--cs-text,1))] font-medium">{c.title}</span>
              <span className="font-mono text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">{c.id}</span>
            </div>
            <p className="text-[length:calc(12px*var(--cs-text,1))] text-dim">
              {c.files} files · {formatBytes(c.bytes)} · by {c.author}
              {c.pending && <span className="text-accent-ink"> · not shared yet</span>}
            </p>
          </div>
{!phone && (
          <button
            type="button"
            data-testid={`collection-remove-${c.id}`}
            aria-label={`Remove ${c.title}`}
            onClick={() => void remove(c)}
            className="grid size-7 shrink-0 place-items-center rounded-md text-dim hover:bg-raised hover:text-danger"
          >
            <Trash2 size={14} />
          </button>
)}
        </div>
      ))}
    </Card>
  );
}
