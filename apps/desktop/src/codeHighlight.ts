// Code highlighting for Markdown replies: a Streamdown code plugin limited to
// the languages Claude commonly writes. (@streamdown/code imports every Shiki
// grammar, which put ~11 MB of chunks into the app.) Grammars load on first
// use; other languages render as plain monospace.

// The highlighter itself loads with the first code block, not with the app.
import type { HighlighterCore, LanguageInput } from "@shikijs/core";
import githubDark from "@shikijs/themes/github-dark";
import githubLight from "@shikijs/themes/github-light";
import type { BundledLanguage } from "shiki";
import type { CodeHighlighterPlugin, HighlightResult } from "streamdown";

const GRAMMARS: Record<string, () => LanguageInput> = {
  shellscript: () => import("@shikijs/langs/shellscript"),
  shellsession: () => import("@shikijs/langs/shellsession"),
  powershell: () => import("@shikijs/langs/powershell"),
  javascript: () => import("@shikijs/langs/javascript"),
  typescript: () => import("@shikijs/langs/typescript"),
  jsx: () => import("@shikijs/langs/jsx"),
  tsx: () => import("@shikijs/langs/tsx"),
  json: () => import("@shikijs/langs/json"),
  jsonc: () => import("@shikijs/langs/jsonc"),
  python: () => import("@shikijs/langs/python"),
  rust: () => import("@shikijs/langs/rust"),
  go: () => import("@shikijs/langs/go"),
  java: () => import("@shikijs/langs/java"),
  kotlin: () => import("@shikijs/langs/kotlin"),
  swift: () => import("@shikijs/langs/swift"),
  c: () => import("@shikijs/langs/c"),
  cpp: () => import("@shikijs/langs/cpp"),
  csharp: () => import("@shikijs/langs/csharp"),
  ruby: () => import("@shikijs/langs/ruby"),
  php: () => import("@shikijs/langs/php"),
  sql: () => import("@shikijs/langs/sql"),
  html: () => import("@shikijs/langs/html"),
  css: () => import("@shikijs/langs/css"),
  scss: () => import("@shikijs/langs/scss"),
  yaml: () => import("@shikijs/langs/yaml"),
  toml: () => import("@shikijs/langs/toml"),
  ini: () => import("@shikijs/langs/ini"),
  xml: () => import("@shikijs/langs/xml"),
  markdown: () => import("@shikijs/langs/markdown"),
  diff: () => import("@shikijs/langs/diff"),
  docker: () => import("@shikijs/langs/docker"),
  make: () => import("@shikijs/langs/make"),
  graphql: () => import("@shikijs/langs/graphql"),
  lua: () => import("@shikijs/langs/lua"),
};

const ALIASES: Record<string, string> = {
  sh: "shellscript", bash: "shellscript", zsh: "shellscript", shell: "shellscript", console: "shellsession",
  ps1: "powershell", js: "javascript", mjs: "javascript", cjs: "javascript", ts: "typescript", mts: "typescript",
  py: "python", rs: "rust", golang: "go", kt: "kotlin", "c++": "cpp", cs: "csharp", "c#": "csharp", rb: "ruby",
  yml: "yaml", md: "markdown", patch: "diff", dockerfile: "docker", makefile: "make", gql: "graphql",
  svg: "xml", htm: "html", json5: "jsonc",
};

const THEMES: [typeof githubLight, typeof githubDark] = [githubLight, githubDark];

/** Our grammar id for a fence's language tag, or null if we don't highlight it. */
export function grammarFor(tag: string): string | null {
  const t = tag.trim().toLowerCase();
  const id = ALIASES[t] ?? t;
  return id in GRAMMARS ? id : null;
}

let highlighter: Promise<HighlighterCore> | null = null;
const loading = new Map<string, Promise<void>>();
const cache = new Map<string, HighlightResult>();
const CACHE_LIMIT = 500;

function getHighlighter(): Promise<HighlighterCore> {
  highlighter ??= Promise.all([import("@shikijs/core"), import("@shikijs/engine-javascript")]).then(([core, regex]) =>
    core.createHighlighterCore({
      themes: THEMES,
      langs: [],
      engine: regex.createJavaScriptRegexEngine({ forgiving: true }),
    }),
  );
  return highlighter;
}

async function ready(lang: string): Promise<HighlighterCore> {
  const hl = await getHighlighter();
  if (!hl.getLoadedLanguages().includes(lang)) {
    let p = loading.get(lang);
    if (!p) {
      p = hl.loadLanguage(GRAMMARS[lang]());
      loading.set(lang, p);
    }
    await p;
  }
  return hl;
}

export const codePlugin: CodeHighlighterPlugin = {
  name: "shiki",
  type: "code-highlighter",
  supportsLanguage: (language) => grammarFor(language) !== null,
  getSupportedLanguages: () => Object.keys(GRAMMARS) as BundledLanguage[],
  getThemes: () => THEMES,
  highlight({ code, language }, callback) {
    const lang = grammarFor(language);
    if (!lang) return null;
    const key = `${lang}\n${code}`;
    const hit = cache.get(key);
    if (hit) return hit;
    ready(lang)
      .then((hl) => {
        const result = hl.codeToTokens(code, { lang, themes: { light: "github-light", dark: "github-dark" } });
        if (cache.size >= CACHE_LIMIT) cache.delete(cache.keys().next().value!);
        cache.set(key, result);
        callback?.(result);
      })
      .catch((err) => console.error("code highlighting failed:", err));
    return null;
  },
};
