import { Check, Copy, RefreshCw, Smartphone, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import { computer, timeAgo } from "../format";
import type { Device } from "../types";

/** Where the phone web app is hosted unless set in Settings. */
export const DEFAULT_PHONE_WEB = "https://app.commonshell.com";

/**
 * Settings → Phone: pair a phone to continue sessions from it, in the phone
 * web app (any iPhone or Android browser, installable to the home screen). The
 * phone connects over the sync link (iroh), end-to-end encrypted, from any
 * network. A browser always goes through a relay, which can't read it.
 */
export function PhonePairing(props: {
  /** Where the phone web app is (Settings → Phone). */
  webUrl: string;
  onWebUrl: (url: string | null) => void | Promise<void>;
  keepAwake: boolean;
  onKeepAwake: (on: boolean) => void;
  openAtLogin: boolean;
  onOpenAtLogin: (on: boolean) => void;
}): React.JSX.Element {
  const [devices, setDevices] = useState<Device[] | null>(null);
  const [invite, setInvite] = useState<{ svg: string; code: string; link?: string; expires: number } | null>(null);
  const [copied, setCopied] = useState(false);
  const [web, setWeb] = useState(props.webUrl);
  const [savingWeb, setSavingWeb] = useState(false);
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
      // An expired code is swapped for a fresh one, so the QR on screen
      // always works.
      if (Date.now() > invite.expires) {
        setInvite({ ...invite, expires: Infinity });
        void pair();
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
      const r = await api.syncInvite(props.webUrl);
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
      <h3 className="px-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">Phone</h3>
      <div className="divide-y divide-line rounded-xl border border-line bg-surface">
        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3">
          <div className="min-w-0">
            <p className="text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">Continue sessions from your phone</p>
            <p className="mt-0.5 max-w-md text-[length:calc(12px*var(--cs-text,1))] text-dim">
              In your phone's browser, on iPhone or Android: no app store. It connects to this {computer} from any network,
              end-to-end encrypted: it passes through a relay, but no server can read it, and you can check it. No account.
            </p>
          </div>
          {!invite && (
            <button
              type="button"
              data-testid="pair-phone"
              onClick={() => void pair()}
              disabled={busy}
              className="flex items-center gap-1.5 rounded-lg bg-ink px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90 disabled:opacity-50"
            >
              <Smartphone size={14} strokeWidth={1.9} /> {busy ? "Preparing…" : "Pair a phone"}
            </button>
          )}
        </div>

        <form
          onSubmit={async (e) => {
            e.preventDefault();
            const url = web.trim();
            setSavingWeb(true);
            try {
              await props.onWebUrl(url === "" || url === DEFAULT_PHONE_WEB ? null : url);
            } finally {
              setSavingWeb(false);
            }
          }}
          className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3"
        >
          <div className="min-w-0">
            <label htmlFor="phone-web" className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
              Web app address
            </label>
            <p className="mt-0.5 text-[length:calc(12px*var(--cs-text,1))] text-dim">Where the phone app is hosted. The pairing code links here.</p>
          </div>
          <div className="flex gap-2">
            <input
              id="phone-web"
              data-testid="phone-web"
              value={web}
              onChange={(e) => setWeb(e.target.value)}
              className="w-64 max-w-full rounded-lg border border-line bg-canvas px-2.5 py-1.5 font-mono text-[length:calc(12.5px*var(--cs-text,1))] text-fg outline-none focus:border-accent"
            />
            {(savingWeb || web.trim() !== props.webUrl) && (
              <button
                type="submit"
                data-testid="phone-web-save"
                disabled={savingWeb}
                className="rounded-lg bg-ink px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90 disabled:opacity-40"
              >
                {savingWeb ? "Saving…" : "Save"}
              </button>
            )}
          </div>
        </form>

        {invite && (
          <div data-testid="pair-code" className="flex flex-wrap items-center gap-5 px-4 py-4">
            {/* The QR is black on white in both themes so any camera reads it. */}
            <div
              className="size-48 shrink-0 overflow-hidden rounded-xl bg-white p-2 [&_svg]:size-full"
              dangerouslySetInnerHTML={{ __html: invite.svg }}
            />
            <div className="flex min-w-0 flex-1 flex-col gap-2">
              <p className="text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">Scan this with your phone's camera</p>
              <ol data-testid="pair-steps" className="list-decimal space-y-1 pl-4 text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
                <li>
                  <span className="text-fg">Android:</span> open the link the camera shows. Commonshell opens in the
                  browser and pairs; then choose Install app (or Add to Home screen).
                </li>
                <li>
                  <span className="text-fg">iPhone:</span> open the link and tap Copy code, then Share → Add to
                  Home Screen; open Commonshell from the home screen and paste the code there.
                </li>
              </ol>
              <button
                type="button"
                data-testid="pair-copy"
                onClick={() => {
                  void navigator.clipboard.writeText(invite.code);
                  setCopied(true);
                  setTimeout(() => setCopied(false), 2000);
                }}
                className="flex items-center gap-1.5 self-start rounded-lg bg-raised px-2.5 py-1 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-fg hover:opacity-90"
              >
                {copied ? <Check size={13} /> : <Copy size={13} />} {copied ? "Copied" : "Copy pairing code"}
              </button>
              <p className="flex items-center gap-1.5 text-[length:calc(12px*var(--cs-text,1))] text-subtle">
                <span className="size-1.5 rounded-full bg-accent cs-pulse" /> Waiting for your phone · works once, for 10
                minutes
              </p>
              <p className="text-[length:calc(12px*var(--cs-text,1))] text-subtle">
                Phone says the code was already used or expired? Get a new one.
              </p>
              <div className="flex gap-2">
                <button
                  type="button"
                  data-testid="pair-new-code"
                  onClick={() => void pair()}
                  disabled={busy}
                  className="flex items-center gap-1.5 rounded-lg bg-raised px-2.5 py-1 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-fg hover:opacity-90 disabled:opacity-50"
                >
                  <RefreshCw size={13} className={busy ? "animate-spin" : undefined} /> {busy ? "Preparing…" : "New code"}
                </button>
                <button
                  type="button"
                  data-testid="pair-cancel"
                  onClick={() => setInvite(null)}
                  className="rounded-lg px-2.5 py-1 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-dim hover:bg-raised hover:text-fg"
                >
                  Cancel
                </button>
              </div>
            </div>
          </div>
        )}

        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3">
          <div className="min-w-0">
            <label htmlFor="keep-awake" className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
              {computer === "Mac" ? "Keep this Mac awake while plugged in" : `Keep this ${computer} awake`}
            </label>
            <p className="mt-0.5 max-w-md text-[length:calc(12px*var(--cs-text,1))] text-dim">
              {computer === "Mac"
                ? "A sleeping Mac can't answer your phone. The screen still turns off; on battery the Mac sleeps as usual. On the same Wi-Fi, your phone can also wake a sleeping Mac."
                : `A sleeping ${computer} can't answer your phone. The screen still turns off. On the same Wi-Fi, your phone can also wake a sleeping ${computer} if its network card allows it.`}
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
          label="Open Commonshell at login"
          hint="Starts in the background with no window, so your phone works after a restart. Closing the window keeps it running; quit from the menu bar."
          on={props.openAtLogin}
          onChange={props.onOpenAtLogin}
        />

        {justPaired && (
          <p className="flex items-center gap-2 px-4 py-2.5 text-[length:calc(12.5px*var(--cs-text,1))] text-ok">
            <Check size={14} strokeWidth={2.2} /> Paired with {justPaired}. Your sessions are now on your phone.
          </p>
        )}

        {devices?.map((d) => (
          <div key={d.id} data-testid="paired-device" className="flex items-center gap-3 px-4 py-2.5">
            <Smartphone size={15} strokeWidth={1.8} className="shrink-0 text-dim" />
            <div className="min-w-0 flex-1">
              <p className="truncate text-[length:calc(13px*var(--cs-text,1))] text-fg">{d.name}</p>
              <p className="text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">
                Paired {timeAgo(Date.parse(d.added_at) / 1000) || "recently"}
              </p>
            </div>
            <button
              type="button"
              aria-label={`Remove ${d.name}`}
              title="Remove this device. It can no longer reach your sessions."
              onClick={() => void remove(d)}
              className="flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim hover:bg-danger-soft hover:text-danger"
            >
              <Trash2 size={13} strokeWidth={1.8} /> Remove
            </button>
          </div>
        ))}

        {error && <p className="px-4 py-2.5 text-[length:calc(12.5px*var(--cs-text,1))] text-danger">{error}</p>}
      </div>
    </section>
  );
}

function SwitchRow(props: { id: string; label: string; hint: string; on: boolean; onChange: (on: boolean) => void }): React.JSX.Element {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3">
      <div className="min-w-0">
        <label htmlFor={props.id} className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
          {props.label}
        </label>
        <p className="mt-0.5 max-w-md text-[length:calc(12px*var(--cs-text,1))] text-dim">{props.hint}</p>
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
