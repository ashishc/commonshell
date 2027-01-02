// A plugin shown inside the main window, as a view like Settings or Projects.
//
// The plugin runs in its own native webview (label `plugin-<id>`: no app commands, only its
// own data), laid over this view's body. A native webview sits above the page, so it hides
// while a menu or dialog is open, and while another view is showing (it keeps running, so a
// recording carries on).

import { ExternalLink, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { pluginsApi, usePlugins } from "../plugins";

const OVERLAY = "[role=menu], [role=dialog], [role=listbox]";

export function PluginView(props: { id: string; visible: boolean; onClose: () => void }): React.JSX.Element {
  const body = useRef<HTMLDivElement>(null);
  const { plugins } = usePlugins();
  const name = plugins.find((p) => p.id === props.id)?.name ?? "Plugin";
  const [where, setWhere] = useState<"panel" | "window" | "error" | null>(null);
  const [error, setError] = useState("");
  const [take, setTake] = useState(0);

  useEffect(() => {
    const el = body.current;
    if (!el || !props.visible) {
      void pluginsApi.hide(props.id).catch(() => {});
      return;
    }
    let frame = 0;
    let gone = false;
    let first = take > 0;
    const place = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (gone) return;
        if (document.querySelector(OVERLAY)) return void pluginsApi.hide(props.id).catch(() => {});
        const r = el.getBoundingClientRect();
        if (r.width < 2 || r.height < 2) return void pluginsApi.hide(props.id).catch(() => {});
        pluginsApi
          .embed(props.id, { x: r.left, y: r.top, width: r.width, height: r.height }, first)
          .then((w) => !gone && setWhere(w))
          .catch((e) => {
            if (gone) return;
            setWhere("error");
            setError(String(e));
          });
        first = false;
      });
    };
    place();
    const ro = new ResizeObserver(place);
    ro.observe(el);
    const mo = new MutationObserver(place);
    mo.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["role"] });
    window.addEventListener("resize", place);
    return () => {
      gone = true;
      cancelAnimationFrame(frame);
      ro.disconnect();
      mo.disconnect();
      window.removeEventListener("resize", place);
      void pluginsApi.hide(props.id).catch(() => {});
    };
  }, [props.id, props.visible, take]);

  const btn = "grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg";
  return (
    <div data-testid={`plugin-view-${props.id}`} className={props.visible ? "absolute inset-0 flex flex-col bg-canvas" : "hidden"}>
      <div className="flex h-9 shrink-0 items-center gap-1 border-b border-line px-3 text-[length:calc(12.5px*var(--cs-text,1))]">
        <span className="font-semibold text-fg">{name}</span>
        <span className="flex-1" />
        <button
          type="button"
          data-testid="plugin-view-popout"
          title="Open in its own window"
          aria-label="Open in its own window"
          className={btn}
          onClick={() => {
            void pluginsApi.open(props.id);
            props.onClose();
          }}
        >
          <ExternalLink size={14} strokeWidth={1.8} />
        </button>
        <button
          type="button"
          data-testid="plugin-view-close"
          title={`Close ${name}`}
          aria-label={`Close ${name}`}
          className={btn}
          onClick={() => {
            void pluginsApi.close(props.id).catch(() => {});
            props.onClose();
          }}
        >
          <X size={15} strokeWidth={1.8} />
        </button>
      </div>
      <div ref={body} data-testid="plugin-view-body" className="relative min-h-0 flex-1">
        {where === "window" && (
          <div className="flex h-full flex-col items-center justify-center gap-3 px-8 text-center text-[length:calc(13px*var(--cs-text,1))] text-subtle">
            {name} is open in its own window.
            <div className="flex gap-2">
              <button
                type="button"
                className="rounded-md border border-line px-3 py-1.5 text-fg hover:bg-raised"
                onClick={() => void pluginsApi.open(props.id)}
              >
                Show that window
              </button>
              <button
                type="button"
                data-testid="plugin-view-take"
                className="rounded-md bg-accent px-3 py-1.5 font-semibold text-accent-fg hover:opacity-90"
                onClick={() => setTake((n) => n + 1)}
              >
                Show it here instead
              </button>
            </div>
          </div>
        )}
        {where === "error" && (
          <div role="alert" className="flex h-full items-center justify-center px-8 text-center text-[length:calc(13px*var(--cs-text,1))] text-danger">
            Couldn't open {name}: {error}
          </div>
        )}
      </div>
    </div>
  );
}
