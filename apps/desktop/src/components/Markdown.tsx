import { memo } from "react";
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

/** Open in the default browser; the app window must never navigate away. */
export function openExternal(url: string): void {
  if (!/^(https?:|mailto:|tel:)/i.test(url)) return;
  if (inTauri) {
    void import("@tauri-apps/plugin-opener").then(({ openUrl }) => openUrl(url)).catch(() => {});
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

const components: Components = {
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
      linkSafety={{ enabled: false }}
      // Long paths and words wrap; code blocks and tables scroll in their own box.
      className="min-w-0 space-y-3 leading-relaxed [overflow-wrap:anywhere]"
    >
      {text}
    </Streamdown>
  );
});
