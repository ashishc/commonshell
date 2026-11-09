import { Check, Copy, FolderPlus, RefreshCw, Search, Trash2, UserPlus } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { library, team, teamAvailable, type Collection, type Hit, type Member, type TeamSettings } from "../team";
import { Card, Row, inputClass } from "./SettingsPanel";

const buttonClass =
  "flex items-center gap-1.5 rounded-lg bg-ink px-3 py-1.5 text-[13px] font-medium text-ink-fg hover:opacity-90 disabled:opacity-40";

const PROVIDERS = ["anthropic", "openai", "groq", "gemini", "azure_openai"];

type Whoami = { team: string; user: string; role: "admin" | "member" };

export function TeamPanel(): React.JSX.Element | null {
  const [reloadKey, setReloadKey] = useState(0);
  if (!teamAvailable) return null;
  return (
    <div className="flex flex-col gap-7">
      <TeamSettingsCard onSaved={() => setReloadKey((k) => k + 1)} />
      <MembersCard reloadKey={reloadKey} />
      <LibraryCard reloadKey={reloadKey} />
    </div>
  );
}

function TeamSettingsCard({ onSaved }: { onSaved: () => void }): React.JSX.Element {
  const [settings, setSettings] = useState<TeamSettings | null>(null);
  const [form, setForm] = useState<Record<string, string>>({});
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback((s: TeamSettings) => {
    setSettings(s);
    setForm({
      PF_TEAM_ID: s.PF_TEAM_ID,
      PF_USER_ID: s.PF_USER_ID,
      PF_MEMORY_WORKER_URL: s.PF_MEMORY_WORKER_URL,
      LLM_PROVIDER: s.LLM_PROVIDER || "anthropic",
      LLM_MODEL: s.LLM_MODEL,
      PF_MEMORY_TOKEN: "",
      LLM_API_KEY: "",
    });
  }, []);

  useEffect(() => {
    team
      .get()
      .then((r) => load(r.settings))
      .catch((e) => setError(String(e)));
  }, [load]);

  const save = async () => {
    setSaving(true);
    setError(null);
    try {
      load((await team.set(form)).settings);
      setSaved(true);
      setTimeout(() => setSaved(false), 2000);
      onSaved();
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const field = (key: string) => ({
    value: form[key] ?? "",
    onChange: (e: React.ChangeEvent<HTMLInputElement | HTMLSelectElement>) =>
      setForm((prev) => ({ ...prev, [key]: e.target.value })),
  });

  if (!settings) {
    return (
      <Card title="Team">
        <p className={`px-4 py-3 text-[12.5px] ${error ? "text-danger" : "text-dim"}`}>{error ?? "Loading…"}</p>
      </Card>
    );
  }
  const secretHint = (set: boolean, otherwise: string) => (set ? "Saved. Leave blank to keep it." : otherwise);

  return (
    <Card title="Team">
      <Row label="Team ID" hint="Same for everyone in the team." htmlFor="team-id">
        <input id="team-id" data-testid="team-id" className={`${inputClass} font-mono`} {...field("PF_TEAM_ID")} />
      </Row>
      <Row label="Your ID" hint="How your learnings and uploads are signed." htmlFor="team-user">
        <input id="team-user" data-testid="team-user" className={`${inputClass} font-mono`} {...field("PF_USER_ID")} />
      </Row>
      <Row label="Worker URL" hint="From your team admin." htmlFor="team-worker">
        <input
          id="team-worker"
          data-testid="team-worker"
          placeholder="https://….workers.dev"
          className={`${inputClass} font-mono`}
          {...field("PF_MEMORY_WORKER_URL")}
        />
      </Row>
      <Row label="Member token" hint={secretHint(settings.PF_MEMORY_TOKEN.set, "From your team admin.")} htmlFor="team-token">
        <input
          id="team-token"
          data-testid="team-token"
          type="password"
          autoComplete="off"
          placeholder={settings.PF_MEMORY_TOKEN.set ? "••••••••" : ""}
          className={`${inputClass} font-mono`}
          {...field("PF_MEMORY_TOKEN")}
        />
      </Row>
      <Row label="LLM provider" htmlFor="team-llm-provider">
        <select id="team-llm-provider" data-testid="team-llm-provider" className={inputClass} {...field("LLM_PROVIDER")}>
          {PROVIDERS.map((p) => (
            <option key={p} value={p}>
              {p}
            </option>
          ))}
        </select>
      </Row>
      <Row label="LLM model" htmlFor="team-llm-model">
        <input
          id="team-llm-model"
          data-testid="team-llm-model"
          placeholder="claude-haiku-5-5"
          className={`${inputClass} font-mono`}
          {...field("LLM_MODEL")}
        />
      </Row>
      <Row label="LLM API key" hint={secretHint(settings.LLM_API_KEY.set, "Used for memory extraction and summaries.")} htmlFor="team-llm-key">
        <input
          id="team-llm-key"
          data-testid="team-llm-key"
          type="password"
          autoComplete="off"
          placeholder={settings.LLM_API_KEY.set ? "••••••••" : ""}
          className={`${inputClass} font-mono`}
          {...field("LLM_API_KEY")}
        />
      </Row>
      <div className="flex items-center justify-end gap-3 px-4 py-3">
        {error && (
          <p data-testid="team-error" className="mr-auto text-[12.5px] text-danger">
            {error}
          </p>
        )}
        {saved && <span className="text-[12px] text-dim">Saved</span>}
        <button type="button" data-testid="team-save" onClick={save} disabled={saving} className={buttonClass}>
          {saving ? "Saving…" : "Save"}
        </button>
      </div>
    </Card>
  );
}

function MembersCard({ reloadKey }: { reloadKey: number }): React.JSX.Element {
  const [me, setMe] = useState<Whoami | null>(null);
  const [members, setMembers] = useState<Member[]>([]);
  const [offline, setOffline] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [newUser, setNewUser] = useState("");
  const [newAdmin, setNewAdmin] = useState(false);
  const [busy, setBusy] = useState(false);
  const [issued, setIssued] = useState<{ user: string; token: string } | null>(null);
  const [copied, setCopied] = useState(false);

  const reload = useCallback(async () => {
    try {
      const [who, list] = await Promise.all([team.whoami(), team.members()]);
      setMe(who);
      setMembers(list);
      setOffline(false);
    } catch {
      setOffline(true);
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload, reloadKey]);

  const add = async () => {
    const user = newUser.trim();
    if (!user) return;
    setBusy(true);
    setError(null);
    try {
      const r = await team.addMember(user, newAdmin);
      setIssued({ user: r.user, token: r.token });
      setNewUser("");
      setNewAdmin(false);
      await reload();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (user: string) => {
    if (!window.confirm(`Remove ${user}? Their token stops working.`)) return;
    setError(null);
    try {
      await team.removeMember(user);
      setIssued((t) => (t?.user === user ? null : t));
      await reload();
    } catch (e) {
      setError(String(e));
    }
  };

  const copy = async () => {
    if (!issued) return;
    await navigator.clipboard.writeText(issued.token);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };

  if (offline || !me) {
    return (
      <Card title="Members">
        <p className="px-4 py-3 text-[12.5px] text-dim">
          {offline ? "Connect to your team's Worker to see members." : "Loading…"}
        </p>
      </Card>
    );
  }

  const isAdmin = me.role === "admin";
  return (
    <Card title="Members">
      {members.map((m) => (
        <div key={m.user} data-testid={`member-${m.user}`} className="flex items-center justify-between gap-3 px-4 py-2.5">
          <div className="flex min-w-0 items-center gap-2">
            <span className="truncate font-mono text-[13px] font-medium">{m.user}</span>
            {m.user === me.user && <span className="text-[12px] text-dim">(you)</span>}
            <span className="rounded bg-raised px-1.5 py-0.5 text-[11px] text-dim">{m.role}</span>
          </div>
          {isAdmin && m.user !== me.user && (
            <button
              type="button"
              data-testid={`member-remove-${m.user}`}
              aria-label={`Remove ${m.user}`}
              onClick={() => void remove(m.user)}
              className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-danger"
            >
              <Trash2 size={14} />
            </button>
          )}
        </div>
      ))}
      {issued && (
        <div data-testid="member-token" className="m-3 rounded-lg border border-line bg-canvas p-3 text-[12.5px]">
          <p className="mb-1.5 text-dim">Token for {issued.user} — shown once. Send it to them privately:</p>
          <div className="flex items-start gap-2">
            <code className="min-w-0 flex-1 font-mono text-[12px] break-all">{issued.token}</code>
            <button
              type="button"
              data-testid="member-token-copy"
              aria-label="Copy token"
              onClick={() => void copy()}
              className="grid size-7 shrink-0 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg"
            >
              {copied ? <Check size={14} /> : <Copy size={14} />}
            </button>
          </div>
        </div>
      )}
      {isAdmin && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void add();
          }}
          className="flex flex-wrap items-center gap-2 px-4 py-2.5"
        >
          <input
            data-testid="member-new"
            aria-label="New member id"
            placeholder="new member id"
            value={newUser}
            onChange={(e) => setNewUser(e.target.value)}
            className={`${inputClass} w-48 font-mono`}
          />
          <label className="flex items-center gap-1.5 text-[12.5px] text-dim">
            <input data-testid="member-new-admin" type="checkbox" checked={newAdmin} onChange={(e) => setNewAdmin(e.target.checked)} />
            Admin
          </label>
          <button type="submit" data-testid="member-add" disabled={busy || !newUser.trim()} className={`${buttonClass} ml-auto`}>
            <UserPlus size={14} />
            Add
          </button>
          {error && <p className="w-full text-[12.5px] text-danger">{error}</p>}
        </form>
      )}
      {!isAdmin && error && <p className="px-4 py-2.5 text-[12.5px] text-danger">{error}</p>}
    </Card>
  );
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function LibraryCard({ reloadKey }: { reloadKey: number }): React.JSX.Element {
  const [collections, setCollections] = useState<Collection[]>([]);
  const [chunks, setChunks] = useState(0);
  const [status, setStatus] = useState<{ text: string; error: boolean } | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [adding, setAdding] = useState(false);
  const [path, setPath] = useState("");
  const [id, setId] = useState("");
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<Hit[] | null>(null);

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
  }, [reload, reloadKey]);

  const sync = async () => {
    setSyncing(true);
    setStatus(null);
    try {
      const r = await library.sync();
      const errors = r.synced.errors;
      setStatus(errors.length ? { text: errors.join("; "), error: true } : { text: "Synced", error: false });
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
      const { added } = await library.add(path.trim(), id.trim() || undefined);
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
        <span className="text-[12.5px] text-dim">
          {collections.length} collections · {chunks} searchable chunks
        </span>
        <button
          type="button"
          data-testid="library-sync"
          onClick={() => void sync()}
          disabled={syncing}
          className="flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-[12.5px] font-medium text-dim hover:bg-raised hover:text-fg disabled:opacity-50"
        >
          <RefreshCw size={14} className={syncing ? "animate-spin" : ""} />
          Sync
        </button>
      </div>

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

      {status && (
        <p
          data-testid="library-status"
          className={`px-4 py-2 text-[12.5px] ${status.error ? "text-danger" : "text-dim"}`}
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
        {hits && hits.length === 0 && <p className="mt-2 text-[12.5px] text-dim">No matches.</p>}
        {hits?.map((h, i) => (
          <div key={`${h.collection}/${h.path}:${h.start_line}`} data-testid={`library-hit-${i}`} className="mt-2.5">
            <div className="font-mono text-[12.5px] text-fg">
              {h.collection}/{h.path}
              {h.start_line > 0 && <span className="text-subtle">{`:${h.start_line}-${h.end_line}`}</span>}
            </div>
            {h.snippet && (
              <pre className="mt-1 max-h-20 overflow-hidden text-[11.5px] whitespace-pre-wrap text-dim">
                {h.snippet.split("\n").slice(0, 3).join("\n")}
              </pre>
            )}
          </div>
        ))}
      </div>

      {collections.map((c) => (
        <div key={c.id} data-testid={`collection-${c.id}`} className="flex items-center justify-between gap-3 px-4 py-2.5">
          <div className="min-w-0">
            <div className="flex items-baseline gap-2">
              <span className="truncate text-[13px] font-medium">{c.title}</span>
              <span className="font-mono text-[11.5px] text-subtle">{c.id}</span>
            </div>
            <p className="text-[12px] text-dim">
              {c.files} files · {formatBytes(c.bytes)} · by {c.author}
              {c.pending && <span className="text-accent"> · not uploaded yet</span>}
            </p>
          </div>
          <button
            type="button"
            data-testid={`collection-remove-${c.id}`}
            aria-label={`Remove ${c.title}`}
            onClick={() => void remove(c)}
            className="grid size-7 shrink-0 place-items-center rounded-md text-dim hover:bg-raised hover:text-danger"
          >
            <Trash2 size={14} />
          </button>
        </div>
      ))}
    </Card>
  );
}
