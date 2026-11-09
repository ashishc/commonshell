import { Check, Smartphone, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import { timeAgo } from "../format";
import type { Device } from "../types";

/**
 * Settings → Phone: pair an Android phone to continue sessions from it. The
 * phone connects peer to peer over the sync link (iroh): end-to-end encrypted,
 * from any network, no account or server of ours.
 */
export function PhonePairing(props: {
  keepAwake: boolean;
  onKeepAwake: (on: boolean) => void;
  openAtLogin: boolean;
  onOpenAtLogin: (on: boolean) => void;
}): React.JSX.Element {
  const [devices, setDevices] = useState<Device[] | null>(null);
  const [invite, setInvite] = useState<{ svg: string; code: string; expires: number } | null>(null);
  const [justPaired, setJustPaired] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const known = useRef<Set<string>>(new Set());

  const load = useCallback(async () => {
    const s = await api.syncStatus();
    const others = s.devices.filter((d) => !d.this_device && !d.revoked_at);
    setDevices(others);
    return others;
  }, []);

  useEffect(() => {
    load()
      .then((d) => (known.current = new Set(d.map((x) => x.id))))
      .catch((e) => setError(String(e)));
  }, [load]);

  // While the code is on screen, watch for the phone to finish pairing.
  useEffect(() => {
    if (!invite) return;
    const timer = setInterval(() => {
      if (Date.now() > invite.expires) {
        setInvite(null);
        return;
      }
      load()
        .then((d) => {
          const fresh = d.find((x) => !known.current.has(x.id));
          if (fresh) {
            known.current.add(fresh.id);
            setJustPaired(fresh.name);
            setInvite(null);
          }
        })
        .catch(() => {});
    }, 1500);
    return () => clearInterval(timer);
  }, [invite, load]);

  const pair = async () => {
    setBusy(true);
    setError(null);
    setJustPaired(null);
    try {
      const r = await api.syncInvite();
      setInvite({ ...r, expires: Date.now() + 10 * 60 * 1000 });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (d: Device) => {
    setError(null);
    try {
      await api.syncRevoke(d.id);
      known.current.delete(d.id);
      await load();
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <section className="flex flex-col gap-2">
      <h3 className="px-1 text-[11px] font-semibold tracking-[0.08em] text-subtle uppercase">Phone</h3>
      <div className="divide-y divide-line rounded-xl border border-line bg-surface">
        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3">
          <div className="min-w-0">
            <p className="text-[13px] font-medium text-fg">Continue sessions from your phone</p>
            <p className="mt-0.5 max-w-md text-[12px] text-dim">
              Your phone connects straight to this Mac, end-to-end encrypted, from any network. No account or server.
            </p>
          </div>
          {!invite && (
            <button
              type="button"
              data-testid="pair-phone"
              onClick={() => void pair()}
              disabled={busy}
              className="flex items-center gap-1.5 rounded-lg bg-ink px-3 py-1.5 text-[12.5px] font-medium text-ink-fg hover:opacity-90 disabled:opacity-50"
            >
              <Smartphone size={14} strokeWidth={1.9} /> {busy ? "Preparing…" : "Pair a phone"}
            </button>
          )}
        </div>

        {invite && (
          <div data-testid="pair-code" className="flex flex-wrap items-center gap-5 px-4 py-4">
            {/* The QR is black on white in both themes so any camera reads it. */}
            <div
              className="size-48 shrink-0 overflow-hidden rounded-xl bg-white p-2 [&_svg]:size-full"
              dangerouslySetInnerHTML={{ __html: invite.svg }}
            />
            <div className="flex min-w-0 flex-1 flex-col gap-2">
              <p className="text-[13px] font-medium text-fg">Scan this with Pathfinder on your phone</p>
              <ol className="list-decimal space-y-1 pl-4 text-[12.5px] text-dim">
                <li>Open Pathfinder on your Android phone.</li>
                <li>Tap Pair with your Mac, then point the camera at this code.</li>
              </ol>
              <p className="flex items-center gap-1.5 text-[12px] text-subtle">
                <span className="size-1.5 rounded-full bg-accent pf-pulse" /> Waiting for your phone · works once, for 10
                minutes
              </p>
              <button
                type="button"
                onClick={() => setInvite(null)}
                className="self-start rounded-lg px-2.5 py-1 text-[12.5px] font-medium text-dim hover:bg-raised hover:text-fg"
              >
                Cancel
              </button>
            </div>
          </div>
        )}

        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3">
          <div className="min-w-0">
            <label htmlFor="keep-awake" className="block text-[13px] font-medium text-fg">
              Keep this Mac awake while plugged in
            </label>
            <p className="mt-0.5 max-w-md text-[12px] text-dim">
              A sleeping Mac can't answer your phone. The screen still turns off; on battery the Mac sleeps as usual. On
              the same Wi-Fi, your phone can also wake a sleeping Mac.
            </p>
          </div>
          <button
            id="keep-awake"
            type="button"
            role="switch"
            aria-checked={props.keepAwake}
            data-testid="keep-awake"
            onClick={() => props.onKeepAwake(!props.keepAwake)}
            className={`relative h-[22px] w-[38px] shrink-0 rounded-full transition-colors ${props.keepAwake ? "bg-ok" : "bg-line-strong"}`}
          >
            <span
              className={`absolute top-[3px] left-[3px] size-4 rounded-full bg-white shadow transition-transform ${
                props.keepAwake ? "translate-x-4" : ""
              }`}
            />
          </button>
        </div>

        <SwitchRow
          id="open-at-login"
          label="Open Pathfinder at login"
          hint="Starts in the background with no window, so your phone works after a restart. Closing the window keeps it running; quit from the menu bar."
          on={props.openAtLogin}
          onChange={props.onOpenAtLogin}
        />

        {justPaired && (
          <p className="flex items-center gap-2 px-4 py-2.5 text-[12.5px] text-ok">
            <Check size={14} strokeWidth={2.2} /> Paired with {justPaired}. Your sessions are now on your phone.
          </p>
        )}

        {devices?.map((d) => (
          <div key={d.id} data-testid="paired-device" className="flex items-center gap-3 px-4 py-2.5">
            <Smartphone size={15} strokeWidth={1.8} className="shrink-0 text-dim" />
            <div className="min-w-0 flex-1">
              <p className="truncate text-[13px] text-fg">{d.name}</p>
              <p className="text-[11.5px] text-subtle">
                Paired {timeAgo(Date.parse(d.added_at) / 1000) || "recently"}
              </p>
            </div>
            <button
              type="button"
              aria-label={`Remove ${d.name}`}
              title="Remove this device. It can no longer reach your sessions."
              onClick={() => void remove(d)}
              className="flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-[12px] font-medium text-dim hover:bg-danger-soft hover:text-danger"
            >
              <Trash2 size={13} strokeWidth={1.8} /> Remove
            </button>
          </div>
        ))}

        {error && <p className="px-4 py-2.5 text-[12.5px] text-danger">{error}</p>}
      </div>
    </section>
  );
}

function SwitchRow(props: { id: string; label: string; hint: string; on: boolean; onChange: (on: boolean) => void }): React.JSX.Element {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3">
      <div className="min-w-0">
        <label htmlFor={props.id} className="block text-[13px] font-medium text-fg">
          {props.label}
        </label>
        <p className="mt-0.5 max-w-md text-[12px] text-dim">{props.hint}</p>
      </div>
      <button
        id={props.id}
        type="button"
        role="switch"
        aria-checked={props.on}
        data-testid={props.id}
        onClick={() => props.onChange(!props.on)}
        className={`relative h-[22px] w-[38px] shrink-0 rounded-full transition-colors ${props.on ? "bg-ok" : "bg-line-strong"}`}
      >
        <span className={`absolute top-[3px] left-[3px] size-4 rounded-full bg-white shadow transition-transform ${props.on ? "translate-x-4" : ""}`} />
      </button>
    </div>
  );
}
