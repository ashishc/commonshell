// Renders the phone app's first screen (src/pwa/shell.tsx) to HTML at build
// time, and puts it inside the page's #root. The browser paints this at once;
// the app replaces it when its script starts. Run after `vite build`.
//
// The renderer is bundled with the shell, so both use one copy of React.
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { build } from "esbuild";

const out = "dist-pwa/index.html";
const bundle = "node_modules/.cache/prerender/shell.cjs";

const entry = `
import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { PhoneShell } from "./src/pwa/shell.tsx";
export const html = renderToString(createElement(PhoneShell));
`;

await mkdir("node_modules/.cache/prerender", { recursive: true });
await build({
  stdin: { contents: entry, resolveDir: process.cwd(), loader: "tsx", sourcefile: "shell-entry.tsx" },
  outfile: bundle,
  bundle: true,
  format: "cjs",
  platform: "node",
  jsx: "automatic",
  target: "node20",
  define: { "process.env.NODE_ENV": '"production"' },
  logLevel: "warning",
});

const require = createRequire(import.meta.url);
const { html } = require(`${process.cwd()}/${bundle}`);
const page = await readFile(out, "utf8");
const root = '<div id="root" style="height: 100dvh"></div>';
if (!page.includes(root)) throw new Error(`${out} has no #root to fill`);
await writeFile(out, page.replace(root, `<div id="root" style="height: 100dvh">${html}</div>`));
console.log(`prerendered the phone shell into ${out} (${html.length} bytes)`);
