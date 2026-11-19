import { useEffect, useRef, useState } from "react";
import { sessions, type SessionInfo } from "../sessions";

// A terminal tab on the phone: what the Mac's terminal shows now, read-only,
// refreshed while it's on screen. It reads the Mac's parsed screen (a few KB)
// rather than the scrollback, so full-screen programs draw right, and it never
// resizes the Mac's terminal: the text is scaled to the phone's width instead.

const REFRESH_MS = 1200;
/** Below this the text is too small to read: scroll sideways instead. */
const MIN_FONT = 7.5;
const MAX_FONT = 12;
/** A monospace character's width, as a share of its font size. */
const CHAR_WIDTH = 0.602;

export function PhoneTerminal(props: { session: SessionInfo }): React.JSX.Element {
  const id = props.session.id;
  const [screen, setScreen] = useState<{ text: string; cols: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);

  useEffect(() => {
    let live = true;
    let timer = 0;
    const tick = async () => {
      if (document.visibilityState === "visible") {
        try {
          const s = await sessions.ptyScreen(id);
          if (!live) return;
          setScreen({ text: s.text.replace(/\s+$/, ""), cols: s.cols });
          setError(null);
        } catch (e) {
          if (live) setError(String(e));
        }
      }
      if (live) timer = window.setTimeout(tick, REFRESH_MS);
    };
    void tick();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [id]);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const pad = 24;
  const fit = screen && width ? (width - pad) / (screen.cols * CHAR_WIDTH) : MAX_FONT;
  const font = Math.max(MIN_FONT, Math.min(MAX_FONT, fit));

  return (
    <div className="flex h-full flex-col bg-canvas">
      <div ref={box} data-testid="phone-terminal" className="min-h-0 flex-1 overflow-auto p-3">
        {screen ? (
          <pre
            style={{ fontSize: font, lineHeight: 1.35 }}
            className="min-h-full w-max min-w-full rounded-xl bg-[#0f1311] p-3 font-mono whitespace-pre text-[#cfd8d3]"
          >
            {screen.text || " "}
          </pre>
        ) : (
          <p className="px-1 py-6 text-center text-[length:calc(13px*var(--cs-text,1))] text-dim">{error ?? "Loading the terminal…"}</p>
        )}
      </div>
      <p className="shrink-0 border-t border-line px-4 py-2 text-[length:calc(12px*var(--cs-text,1))] text-subtle">
        Read-only on the phone. Type in this terminal on your Mac.
      </p>
    </div>
  );
}
