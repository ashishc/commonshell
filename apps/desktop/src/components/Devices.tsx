import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { Device } from "../types";

type Status = { id: string; name: string; devices: Device[] };

const POLL_MS = 2000;
const INVITE_MS = 10 * 60 * 1000;

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function relative(iso: string): string {
  const diff = Date.now() - new Date(iso).getTime();
  if (diff < 60_000) return "just now";
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)} min ago`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} h ago`;
  return new Date(iso).toLocaleDateString();
}

function statusText(d: Device): string {
  if (d.this_device) return "This device";
  if (d.revoked_at) return "Revoked";
  if (d.last_sync_at) return `Synced ${relative(d.last_sync_at)}`;
  return "Not synced yet";
}

export function Devices(): React.JSX.Element {
  const [status, setStatus] = useState<Status | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [invite, setInvite] = useState<{ code: string; svg: string } | null>(null);
  const [copied, setCopied] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  const [code, setCode] = useState("");
  const [joining, setJoining] = useState(false);
  const [confirming, setConfirming] = useState<string | null>(null);
  const stopPolling = useRef<() => void>(() => {});

  const load = useCallback(async () => {
    try {
      setStatus(await api.syncStatus());
      setError(null);
    } catch (e) {
      setError(message(e));
    }
  }, []);

  useEffect(() => {
    void load();
    return () => stopPolling.current();
  }, [load]);

  const syncNow = async () => {
    setSyncing(true);
    try {
      const failed = (await api.syncNow()).filter((r) => !r.ok);
      setError(failed.length ? failed.map((r) => r.error ?? "sync failed").join("; ") : null);
    } catch (e) {
      setError(message(e));
    } finally {
      setSyncing(false);
      await load();
    }
  };

  const showCode = async () => {
    stopPolling.current();
    try {
      const inv = await api.syncInvite();
      const before = new Set(status?.devices.map((d) => d.id));
      setInvite(inv);
      setDone(null);
      // Watch for the other device to join.
      const poll = setInterval(async () => {
        try {
          const s = await api.syncStatus();
          const added = s.devices.find((d) => !before.has(d.id));
          if (added) {
            stopPolling.current();
            setInvite(null);
            setStatus(s);
            setDone(`Paired with ${added.name}.`);
          }
        } catch {
          // keep polling
        }
      }, POLL_MS);
      const expire = setTimeout(() => {
        stopPolling.current();
        setInvite(null);
      }, INVITE_MS);
      stopPolling.current = () => {
        clearInterval(poll);
        clearTimeout(expire);
      };
    } catch (e) {
      setError(message(e));
    }
  };

  const copy = () => {
    if (!invite) return;
    navigator.clipboard
      .writeText(invite.code)
      .then(() => {
        setCopied(true);
        setTimeout(() => setCopied(false), 2000);
      })
      .catch(() => {});
  };

  const join = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = code.trim();
    if (!trimmed) return;
    setJoining(true);
    try {
      await api.syncJoin(trimmed);
      setCode("");
      setError(null);
      setDone("Paired.");
      await load();
    } catch (err) {
      setError(message(err));
    } finally {
      setJoining(false);
    }
  };

  const revoke = async (id: string) => {
    if (confirming !== id) {
      setConfirming(id);
      return;
    }
    setConfirming(null);
    try {
      await api.syncRevoke(id);
      await load();
    } catch (e) {
      setError(message(e));
    }
  };

  const alert = error && (
    <p role="alert" data-testid="error" className="text-red-600 dark:text-red-400">
      {error}
    </p>
  );

  if (!status) {
    return (
      <div className="flex flex-col gap-3">
        {alert}
        {error && (
          <button
            type="button"
            data-testid="sync-retry"
            onClick={() => void load()}
            className="min-h-12 rounded-xl border border-zinc-200 bg-white px-5 dark:border-zinc-800 dark:bg-zinc-900"
          >
            Retry
          </button>
        )}
      </div>
    );
  }

  const others = status.devices.filter((d) => !d.this_device);

  return (
    <div className="flex flex-col gap-4">
      <div>
        <h2 className="text-[length:calc(1.125rem*var(--cs-text,1))] leading-[calc(1.75rem*var(--cs-text,1))] font-semibold">Devices</h2>
        <p className="text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] text-zinc-500 dark:text-zinc-400">This device: {status.name}</p>
      </div>
      {alert}

      <ul data-testid="device-list" className="flex flex-col gap-2">
        {status.devices.map((d) => (
          <li
            key={d.id}
            data-testid="device"
            data-device-id={d.id}
            className={`flex items-center gap-3 rounded-xl border border-zinc-200 bg-white p-4 dark:border-zinc-800 dark:bg-zinc-900 ${
              d.revoked_at ? "opacity-60" : ""
            }`}
          >
            <div className="min-w-0 flex-1">
              <p>
                <span className="font-medium">{d.name}</span>{" "}
                <span className="text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] text-zinc-500 dark:text-zinc-400">{statusText(d)}</span>
              </p>
              {d.last_error && !d.revoked_at && !d.this_device && (
                <p data-testid="device-error" className="line-clamp-2 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] text-amber-600 dark:text-amber-400">
                  {d.last_error}
                </p>
              )}
            </div>
            {!d.this_device && !d.revoked_at && (
              <button
                type="button"
                data-testid="device-revoke"
                data-confirm={confirming === d.id ? "true" : undefined}
                onClick={() => void revoke(d.id)}
                className={`min-h-12 rounded-lg px-4 ${
                  confirming === d.id
                    ? "bg-red-600 text-white"
                    : "border border-red-600 text-red-600 dark:border-red-500 dark:text-red-400"
                }`}
              >
                {confirming === d.id ? "Confirm" : "Remove"}
              </button>
            )}
          </li>
        ))}
      </ul>
      {others.length === 0 && (
        <p data-testid="devices-empty" className="text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] text-zinc-500 dark:text-zinc-400">
          No other devices yet. Pair one below.
        </p>
      )}

      <button
        type="button"
        data-testid="sync-now"
        onClick={() => void syncNow()}
        disabled={syncing}
        className="min-h-12 w-full rounded-xl border border-zinc-200 bg-white font-medium disabled:opacity-60 dark:border-zinc-800 dark:bg-zinc-900"
      >
        {syncing ? "Syncing…" : "Sync now"}
      </button>

      <section className="flex flex-col gap-3">
        <h3 className="font-semibold">Pair a device</h3>
        {done && (
          <p data-testid="pair-done" className="text-green-600 dark:text-green-400">
            {done}
          </p>
        )}
        {invite ? (
          <div className="flex flex-col gap-2">
            {/* Our backend generates this SVG. White in dark mode too, so it scans. */}
            <div
              data-testid="pair-qr"
              className="mx-auto w-60 rounded-xl bg-white p-2"
              dangerouslySetInnerHTML={{ __html: invite.svg }}
            />
            <code
              data-testid="pair-code"
              className="block break-all rounded-lg bg-zinc-100 p-2 text-[length:calc(0.75rem*var(--cs-text,1))] leading-[calc(1rem*var(--cs-text,1))] dark:bg-zinc-800"
            >
              {invite.code}
            </code>
            <button
              type="button"
              data-testid="pair-copy"
              onClick={copy}
              className="min-h-12 rounded-xl border border-zinc-200 bg-white px-5 dark:border-zinc-800 dark:bg-zinc-900"
            >
              {copied ? "Copied" : "Copy code"}
            </button>
            <p className="text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] text-zinc-500 dark:text-zinc-400">
              On the other device, open Devices and enter this code. It works once, for 10 minutes.
            </p>
          </div>
        ) : (
          <button
            type="button"
            data-testid="pair-show"
            onClick={() => void showCode()}
            className="min-h-12 self-start rounded-xl bg-indigo-600 px-5 font-medium text-white hover:bg-indigo-500"
          >
            Show pairing code
          </button>
        )}
        <form data-testid="pair-join" onSubmit={join} className="flex gap-2">
          <input
            data-testid="pair-input"
            value={code}
            onChange={(e) => setCode(e.target.value)}
            placeholder="Paste a pairing code"
            aria-label="Pairing code"
            autoComplete="off"
            disabled={joining}
            className="min-h-12 w-full min-w-0 flex-1 rounded-xl border border-zinc-200 bg-white px-4 dark:border-zinc-800 dark:bg-zinc-900"
          />
          <button
            type="submit"
            data-testid="pair-submit"
            disabled={joining}
            className="min-h-12 rounded-xl bg-indigo-600 px-5 font-medium text-white hover:bg-indigo-500 disabled:opacity-60"
          >
            {joining ? "Pairing…" : "Pair"}
          </button>
        </form>
      </section>
    </div>
  );
}
