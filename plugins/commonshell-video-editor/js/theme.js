// Loaded before first paint (a file, not inline: plugins run under script-src 'self').
// Follow Commonshell's theme: the app passes ?theme= when it opens the editor and calls
// __csSetTheme whenever it changes. Opened on its own, follow the system's.
(() => {
  const t = new URLSearchParams(location.search).get("theme");
  const sys = matchMedia("(prefers-color-scheme: dark)");
  window.__csSetTheme = (v) => { document.documentElement.dataset.theme = v === "dark" ? "dark" : "light"; };
  window.__csSetTheme(t === "dark" || t === "light" ? t : sys.matches ? "dark" : "light");
  if (t !== "dark" && t !== "light") sys.addEventListener("change", () => window.__csSetTheme(sys.matches ? "dark" : "light"));
})();
