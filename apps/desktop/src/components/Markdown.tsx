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

const components: Components = {
  a: ({ href, children }) => (
    <a
      href={href}
      title={href}
      onClick={(e) => {
        e.preventDefault();
        if (href) openExternal(href);
      }}
      className="font-medium text-fg underline decoration-accent/70 decoration-[1.5px] underline-offset-[3px] hover:decoration-accent"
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
      className="min-w-0 space-y-3 leading-relaxed"
    >
      {text}
    </Streamdown>
  );
});
