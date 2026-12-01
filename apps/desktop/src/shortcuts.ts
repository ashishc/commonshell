// The app's shortcuts on Windows and Linux. On a Mac the native menu has them
// (⌘T, ⌘W, …); elsewhere the web view keeps key presses from the menu, and plain
// Ctrl+letter belongs to the terminal and to Claude Code, so the page handles
// them itself with Shift added, as Windows Terminal does. The labels come from
// `appKeys` in format.ts; keep the two in step.

/** The menu item (`session:…`, as the native menu sends) a key press stands for. */
export function shortcutFor(e: Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "shiftKey" | "altKey" | "metaKey">): string | null {
  if (!e.ctrlKey || e.metaKey) return null;
  const { shiftKey: shift, altKey: alt } = e;
  // Keys typed by software (on-screen keyboards, remote desktop, automation)
  // can come without a physical key code; then the key itself says which.
  const code = e.code || (/^[a-z]$/i.test(e.key) ? `Key${e.key.toUpperCase()}` : /^[1-9]$/.test(e.key) ? `Digit${e.key}` : "");
  if (e.key === "Tab" && !alt) return shift ? "session:prev" : "session:next";
  if (e.key === "PageDown" && !shift && !alt) return "session:next";
  if (e.key === "PageUp" && !shift && !alt) return "session:prev";
  if (e.key === "," && !shift && !alt) return "session:settings";
  const digit = /^Digit([1-9])$/.exec(code);
  if (digit && !shift && !alt) return `session:goto:${digit[1]}`;
  if (!shift) return null;
  const letter = /^Key([A-Z])$/.exec(code)?.[1];
  if (alt) return letter === "T" ? "session:shell" : null;
  switch (letter) {
    case "T":
      return "session:new";
    case "W":
      return "session:close";
    case "O":
      return "session:list";
    case "B":
      return "session:sidebar";
    default:
      return null;
  }
}
