import { memo, useRef } from "react";
import { Streamdown, defaultRehypePlugins, type Components } from "streamdown";
import { codePlugin } from "../codeHighlight";

// Claude's replies as Markdown: GFM tables and task lists, Shiki-highlighted
// code (light/dark themes follow <html data-theme>), copy buttons.
// Raw HTML is shown as text: when Claude writes `<div>` in prose it means the
// characters, and nothing it writes should become live markup in the app.

// Without `raw`, HTML in the source stays text; sanitize and harden still run.
const rehypePlugins = [defaultRehypePlugins.sanitize, defaultRehypePlugins.harden];

// Downloads go through <a download>, which the app window can't save.
const controls = { code: { copy: true, download: false }, table: { copy: true, download: false, fullscreen: true } };

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

let opener: Promise<typeof import("@tauri-apps/plugin-opener")> | null = null;

/** Open in the default browser; the app window must never navigate away. */
export function openExternal(url: string): void {
  if (!/^(https?:|mailto:|tel:)/i.test(url)) return;
  if (inTauri) {
    // Reuse one module-load promise so rapid clicks open in FIFO order rather
    // than racing separate dynamic import() callbacks while the chunk loads.
    opener ??= import("@tauri-apps/plugin-opener").catch((err) => {
      opener = null;
      throw err;
    });
    void opener.then(({ openUrl }) => openUrl(url)).catch(() => {});
  } else {
    window.open(url, "_blank", "noopener,noreferrer");
  }
}

/** Web addresses in plain text. A trailing `.`, `,`, `!` and the like, or a
 * `)`, `]` or `}` that wasn't opened inside it, end the sentence, not the address. */
const URL_IN_TEXT = /\bhttps?:\/\/[^\s<>"'`]+/gi;

function trimUrl(url: string): string {
  let end = url.length;
  for (;;) {
    const c = url[end - 1];
    const open = { ")": "(", "]": "[", "}": "{" }[c ?? ""];
    const count = (ch: string) => url.slice(0, end).split(ch).length - 1;
    if (c && ".,;:!?".includes(c)) end--;
    else if (open && count(open) < count(c)) end--;
    else return url.slice(0, end);
  }
}

/** The pieces of `text`: strings, and links (`[url]`). `cutAt`: where the
 * text was cut short; an address reaching it is incomplete, so stays text. */
export function splitLinks(text: string, cutAt?: number): (string | [string])[] {
  const out: (string | [string])[] = [];
  let at = 0;
  for (const m of text.matchAll(URL_IN_TEXT)) {
    if (cutAt !== undefined && m.index + m[0].length >= cutAt) break;
    const url = trimUrl(m[0]);
    if (m.index > at) out.push(text.slice(at, m.index));
    out.push([url]);
    at = m.index + url.length;
  }
  if (at < text.length) out.push(text.slice(at));
  return out;
}

// Long addresses wrap anywhere rather than widen the chat (a phone would scroll sideways).
const linkClass = "[overflow-wrap:anywhere] underline decoration-accent/70 decoration-[1.5px] underline-offset-[3px] hover:decoration-accent";

/** Plain text (a message, tool output) with its web addresses clickable: they open in the browser. */
export const Linkified = memo(function Linkified({ text, cutAt }: { text: string; cutAt?: number }): React.JSX.Element {
  return (
    <>
      {splitLinks(text, cutAt).map((piece, i) =>
        typeof piece === "string" ? (
          piece
        ) : (
          <a
            key={i}
            href={piece[0]}
            title={piece[0]}
            data-testid="text-link"
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              openExternal(piece[0]);
            }}
            className={linkClass}
          >
            {piece[0]}
          </a>
        ),
      )}
    </>
  );
});

/** Narrowest a column can be dragged to, in px. */
const MIN_COLUMN = 48;

/**
 * A table's header cell, with a grip on its right edge: dragging it sets that
 * column's width (the table switches to fixed widths and scrolls sideways when
 * wider than the reply); double-clicking puts every column back to fit its text.
 */
function ResizableTh({ children, style, className, node: _node, ...props }: React.ComponentProps<"th"> & { node?: unknown }): React.JSX.Element {
  const ref = useRef<HTMLTableCellElement>(null);
  const start = (e: React.PointerEvent<HTMLSpanElement>) => {
    const th = ref.current;
    const table = th?.closest("table");
    if (!th || !table || e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const heads = [...(th.parentElement?.children ?? [])] as HTMLElement[];
    // Fix every column at its width now, so only the dragged one moves.
    if (!table.dataset.resized) {
      const widths = heads.map((h) => h.getBoundingClientRect().width);
      heads.forEach((h, i) => (h.style.width = `${widths[i]}px`));
      table.style.width = `${widths.reduce((a, b) => a + b, 0)}px`;
      table.style.tableLayout = "fixed";
      table.dataset.resized = "1";
    }
    const x0 = e.clientX;
    const w0 = th.getBoundingClientRect().width;
    const t0 = table.getBoundingClientRect().width;
    // On the window, so the drag keeps going when the pointer leaves the grip.
    const move = (m: PointerEvent) => {
      const w = Math.max(MIN_COLUMN, w0 + m.clientX - x0);
      th.style.width = `${w}px`;
      table.style.width = `${t0 + w - w0}px`;
    };
    const end = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", end);
      window.removeEventListener("pointercancel", end);
      document.body.style.cursor = "";
    };
    document.body.style.cursor = "col-resize";
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", end);
    window.addEventListener("pointercancel", end);
  };
  const reset = (e: React.MouseEvent) => {
    e.stopPropagation();
    const table = ref.current?.closest("table");
    if (!table) return;
    for (const h of table.querySelectorAll<HTMLElement>("thead th")) h.style.width = "";
    table.style.width = "";
    table.style.tableLayout = "";
    delete table.dataset.resized;
  };
  return (
    <th ref={ref} style={style} data-streamdown="table-header-cell" className={`relative px-3 py-2 text-left align-top text-sm font-semibold ${className ?? ""}`} {...props}>
      {children}
      <span
        role="separator"
        aria-orientation="vertical"
        aria-label="Drag to resize this column, double-click to fit"
        title="Drag to resize · double-click to fit"
        data-testid="table-col-resize"
        onPointerDown={start}
        onDoubleClick={reset}
        onClick={(e) => e.stopPropagation()}
        className="absolute top-0 right-0 z-10 h-full w-2 cursor-col-resize touch-none select-none after:absolute after:inset-y-1 after:right-0 after:w-px after:bg-line hover:after:w-0.5 hover:after:bg-accent"
      />
    </th>
  );
}

const components: Components = {
  th: ResizableTh,
  a: ({ href, children }) => (
    <a
      href={href}
      title={href}
      onClick={(e) => {
        e.preventDefault();
        if (href) openExternal(href);
      }}
      className={`font-medium text-fg ${linkClass}`}
    >
      {children}
    </a>
  ),
};

export const Markdown = memo(function Markdown({ text }: { text: string }): React.JSX.Element {
  return (
    <Streamdown
      mode="static"
      plugins={{ code: codePlugin }}
      rehypePlugins={rehypePlugins}
      components={components}
      controls={controls}
      // Tables show every row: no box of their own to scroll up and down in.
      tableMaxHeight="none"
      linkSafety={{ enabled: false }}
      // Long paths and words wrap; code blocks and tables scroll in their own box.
      className="min-w-0 space-y-3 leading-relaxed [overflow-wrap:anywhere]"
    >
      {text}
    </Streamdown>
  );
});
