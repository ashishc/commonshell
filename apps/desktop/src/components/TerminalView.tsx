import { RotateCw } from "lucide-react";
import { useEffect, useRef } from "react";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Terminal, type ITheme } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { decodeBase64, HOME_QUESTION, onSessionEvent, sessionEventsReady, sessions, type SessionInfo } from "../sessions";
import { TerminalPromptCard } from "./PermissionCard";
import { currentTheme, onThemeChange } from "../theme";
import { openExternal } from "./Markdown";

// Matched to the app palette (index.css): surface background, gold cursor.
const DARK: ITheme = {
  background: "#131715", foreground: "#e7ebe9", cursor: "#f0b232", cursorAccent: "#131715",
  selectionBackground: "#f0b23238",
  black: "#1b201e", red: "#f0695e", green: "#3cc489", yellow: "#f0b232", blue: "#6aa8f7", magenta: "#c79bf2", cyan: "#4fc7c4", white: "#c9d0cc",
  brightBlack: "#69736e", brightRed: "#ff8a80", brightGreen: "#62d9a3", brightYellow: "#ffcb5c", brightBlue: "#8fbfff", brightMagenta: "#dab8ff", brightCyan: "#78dcd9", brightWhite: "#f4f6f5",
};
const LIGHT: ITheme = {
  background: "#ffffff", foreground: "#141917", cursor: "#b97f05", cursorAccent: "#ffffff",
  selectionBackground: "#c98a0428",
  // Every colour reads at 4.5:1 or more on the white background.
  black: "#141917", red: "#b3322a", green: "#16784f", yellow: "#875d00", blue: "#2563c9", magenta: "#8a4fc4", cyan: "#0f6f6c", white: "#656e6a",
  brightBlack: "#4b5450", brightRed: "#c23a30", brightGreen: "#1a8659", brightYellow: "#946800", brightBlue: "#2f6bd0", brightMagenta: "#8f52cc", brightCyan: "#127a76", brightWhite: "#cbd0cd",
};

/**
 * The interactive `claude` TUI for one session. Stays mounted while its tab is
 * hidden so the screen survives tab switches. On mount it loads the scrollback,
 * then applies live chunks by byte offset, dropping what the scrollback already
 * covered.
 */
export function TerminalView({ session, active }: { session: SessionInfo; active: boolean }): React.JSX.Element {
  const rootRef = useRef<HTMLDivElement>(null);
  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<{ term: Terminal; fit: () => void } | null>(null);
  const id = session.id;

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const term = new Terminal({
      fontFamily: 'ui-monospace, "SF Mono", Menlo, monospace',
      fontSize: 13,
      lineHeight: 1.25,
      cursorBlink: true,
      scrollback: 10_000,
      theme: currentTheme() === "dark" ? DARK : LIGHT,
      // Links the program marks as links (OSC 8) open in the browser; openExternal
      // takes only http(s), mailto and tel.
      linkHandler: { activate: (_e, uri) => openExternal(uri), allowNonHttpProtocols: true },
    });
    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    // Web addresses in the output open in the browser on a click.
    term.loadAddon(new WebLinksAddon((_e, uri) => openExternal(uri)));
    term.open(host);
    // Cmd shortcuts belong to the app (new tab, close tab, switch tab).
    term.attachCustomKeyEventHandler((e) => !e.metaKey);

    let alive = true;
    let ready = false;
    let offset = 0; // bytes of the current process already on screen
    const pending: { offset: number; bytes: Uint8Array }[] = [];

    const apply = (chunkOffset: number, bytes: Uint8Array) => {
      const end = chunkOffset + bytes.length;
      if (end <= offset) return; // already shown
      if (chunkOffset > offset) {
        void reload(); // missed something; start over from the scrollback
        return;
      }
      term.write(bytes.subarray(offset - chunkOffset));
      offset = end;
    };

    const reload = async () => {
      ready = false;
      pending.length = 0;
      try {
        const snap = await sessions.ptySnapshot(id);
        if (!alive) return;
        term.reset();
        term.write(decodeBase64(snap.data));
        offset = snap.offset;
      } catch {
        offset = 0;
      }
      ready = true;
      for (const p of pending.splice(0)) apply(p.offset, p.bytes);
    };

    const off = onSessionEvent((e) => {
      if (!alive || !("id" in e) || e.id !== id) return;
      if (e.type === "pty") {
        const bytes = decodeBase64(e.data);
        if (ready) apply(e.offset, bytes);
        else pending.push({ offset: e.offset, bytes });
      } else if (e.type === "pty_reset") {
        // A new process: its output starts at offset 0.
        term.reset();
        offset = 0;
        pending.length = 0;
      }
    });
    void sessionEventsReady().then(reload);

    // One write at a time, in order (calls can otherwise overtake each other);
    // keys typed meanwhile go together in the next one.
    let queued = "";
    let writing = false;
    const flush = () => {
      if (writing || !queued) return;
      const data = queued;
      queued = "";
      writing = true;
      sessions
        .write(id, data)
        .catch(() => {}) // the process may have exited
        .finally(() => {
          writing = false;
          flush();
        });
    };
    const input = term.onData((data) => {
      queued += data;
      flush();
    });

    let lastSize = "";
    const fit = () => {
      if (host.offsetWidth === 0 || host.offsetHeight === 0) return; // hidden tab
      fitAddon.fit();
      const size = `${term.cols}x${term.rows}`;
      if (size !== lastSize) {
        lastSize = size;
        sessions.resize(id, term.cols, term.rows).catch(() => {});
      }
    };
    let frame = 0;
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(fit);
    });
    observer.observe(host);
    fit();

    const offTheme = onThemeChange((t) => (term.options.theme = t === "dark" ? DARK : LIGHT));
    termRef.current = { term, fit };

    return () => {
      alive = false;
      off();
      input.dispose();
      observer.disconnect();
      cancelAnimationFrame(frame);
      offTheme();
      termRef.current = null;
      term.dispose();
    };
  }, [id]);

  useEffect(() => {
    if (!active) return;
    const t = termRef.current;
    if (!t) return;
    const frame = requestAnimationFrame(() => {
      t.fit();
      // The frame can come late (a busy machine): by then the person may be typing in this
      // tab's own card (the home-folder box). Leave the focus there.
      const focused = document.activeElement;
      if (focused && focused !== document.body && rootRef.current?.contains(focused) && !hostRef.current?.contains(focused)) return;
      t.term.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [active, session.mode]);

  return (
    <div ref={rootRef} className="flex h-full min-h-0 flex-col bg-surface">
      {/* Nothing runs yet, so the card is Commonshell's, not a menu in the terminal. */}
      {session.prompt?.question === HOME_QUESTION && (
        <div className="mx-auto w-full max-w-xl px-4 pt-4">
          <TerminalPromptCard key={session.prompt.question} sessionId={session.id} prompt={session.prompt} />
        </div>
      )}
      <div ref={hostRef} data-testid="terminal" className="min-h-0 flex-1 pt-3 pr-1 pl-4" />
      {session.status === "exited" && (
        <div className="flex items-center justify-between gap-3 border-t border-line bg-canvas px-4 py-2.5">
          <span className="text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
            {session.shell ? "The shell exited." : session.custom_command ? "The command exited." : "Claude stopped in this session."}
          </span>
          <button
            type="button"
            data-testid="terminal-restart"
            onClick={() => sessions.restart(id).catch(() => {})}
            className="flex items-center gap-1.5 rounded-lg bg-ink px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90"
          >
            <RotateCw size={13} strokeWidth={2} /> Restart
          </button>
        </div>
      )}
    </div>
  );
}
