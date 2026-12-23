import { Puzzle, X } from "lucide-react";
import { useEffect, useState } from "react";
import { type PluginInfo, pluginsApi, showPlugin, usePlugins } from "../plugins";

// Tools → Plugins…: optional add-ons. None is installed by default; installing
// one adds it to the Tools menu, and it opens in its own window.

export function PluginsDialog(props: { onClose: () => void }): React.JSX.Element {
  const { plugins, reload } = usePlugins();
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<string | null>(null);

  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === "Escape" && props.onClose();
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, []);

  const run = async (id: string, fn: () => Promise<unknown>) => {
    setBusy(id);
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
      reload();
    }
  };

  const row = (p: PluginInfo) => (
    <li key={p.id} data-testid={`plugin-${p.id}`} className="flex items-start gap-3 rounded-xl border border-line px-4 py-3">
      <span className="mt-0.5 text-dim">
        <Puzzle size={18} strokeWidth={1.8} />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="flex items-baseline gap-2">
          <span className="text-[length:calc(14px*var(--cs-text,1))] font-medium text-fg">{p.name}</span>
          <span className="text-[length:calc(12px*var(--cs-text,1))] text-subtle">
            {p.installed ? `version ${p.installed}${p.update ? ` · ${p.version} available` : ""}` : `version ${p.version}`}
          </span>
        </span>
        <span className="text-[length:calc(12.5px*var(--cs-text,1))] text-dim">{p.description}</span>
        {confirm === p.id && (
          <span className="mt-2 flex flex-wrap items-center gap-2 text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
            Remove {p.name}? What you made with it stays on this computer.
            <button
              type="button"
              data-testid={`plugin-remove-confirm-${p.id}`}
              className="rounded-md bg-danger-soft px-2.5 py-1 font-medium text-danger"
              onClick={() => {
                setConfirm(null);
                void run(p.id, () => pluginsApi.remove(p.id));
              }}
            >
              Remove
            </button>
            <button type="button" className="rounded-md px-2.5 py-1 text-dim hover:bg-raised" onClick={() => setConfirm(null)}>
              Keep
            </button>
          </span>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-1.5">
        {p.installed ? (
          <>
            {p.update && (
              <button
                type="button"
                data-testid={`plugin-update-${p.id}`}
                disabled={busy !== null}
                onClick={() => void run(p.id, () => pluginsApi.install(p.id))}
                className="rounded-md border border-line px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] text-fg hover:bg-raised disabled:opacity-50"
              >
                Update
              </button>
            )}
            <button
              type="button"
              data-testid={`plugin-open-${p.id}`}
              disabled={busy !== null}
              onClick={() => {
                props.onClose();
                showPlugin(p.id);
              }}
              className="rounded-md bg-accent px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-semibold text-accent-fg hover:opacity-90 disabled:opacity-50"
            >
              Open
            </button>
            <button
              type="button"
              data-testid={`plugin-remove-${p.id}`}
              aria-label={`Remove ${p.name}`}
              title="Remove"
              disabled={busy !== null}
              onClick={() => setConfirm(p.id)}
              className="rounded-md px-2 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] text-dim hover:bg-raised disabled:opacity-50"
            >
              Remove
            </button>
          </>
        ) : (
          <button
            type="button"
            data-testid={`plugin-install-${p.id}`}
            disabled={busy !== null}
            onClick={() => void run(p.id, () => pluginsApi.install(p.id))}
            className="rounded-md bg-accent px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-semibold text-accent-fg hover:opacity-90 disabled:opacity-50"
          >
            {busy === p.id ? "Installing…" : "Install"}
          </button>
        )}
      </div>
    </li>
  );

  return (
    <div
      data-testid="plugins-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="plugins-title"
      className="fixed inset-0 z-50 grid place-items-center bg-black/35 p-4"
      onMouseDown={(e) => e.target === e.currentTarget && props.onClose()}
    >
      <div className="flex max-h-[min(640px,92vh)] w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-line bg-surface shadow-pop">
        <div className="flex items-start justify-between gap-4 px-6 pt-5">
          <div className="flex flex-col gap-1">
            <h2 id="plugins-title" className="text-[length:calc(17px*var(--cs-text,1))] font-semibold tracking-tight">
              Plugins
            </h2>
            <p className="text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
              Optional tools that open in their own window. They run on this computer and can't reach your sessions.
            </p>
          </div>
          <button type="button" aria-label="Close" onClick={props.onClose} className="rounded-md p-1 text-dim hover:bg-raised hover:text-fg">
            <X size={16} />
          </button>
        </div>
        <ul className="flex flex-col gap-2 overflow-y-auto px-6 py-4">
          {plugins.length ? plugins.map(row) : <li className="text-dim">No plugins are available.</li>}
        </ul>
        {error && <p className="px-6 pb-4 text-[length:calc(12.5px*var(--cs-text,1))] text-danger">{error}</p>}
        <p className="border-t border-line px-6 py-3 text-[length:calc(12px*var(--cs-text,1))] text-subtle">
          To install a plugin from a folder: <code className="font-mono">cs plugin install &lt;folder&gt;</code>
        </p>
      </div>
    </div>
  );
}
