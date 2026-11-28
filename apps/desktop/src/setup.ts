// What Commonshell needs on this computer (desktop only). Mirrors
// apps/desktop/src-tauri/src/setup.rs; keep in sync.

import { sessionsAvailable } from "./sessions";

export const setupAvailable = sessionsAvailable;

export interface SetupStatus {
  macos: { name?: "Linux" | "Windows"; version: string; supported: boolean; minimum: number };
  claude: { found: boolean; path?: string; version?: string | null; installer: string };
  /** Kiro CLI, optional: tabs can run it instead of Claude Code. */
  kiro?: { found: boolean; path?: string; version?: string | null; signed_in?: boolean };
  chrome: { found: boolean; path?: string | null };
  docker: { found: boolean; path?: string; running: boolean };
  /** `off`: turned off with `cs agent off memory_graph`; learnings stay local. */
  memory_graph: { up: boolean; off?: boolean; url?: string };
  cs: { launcher: string; bundled: boolean; on_path: boolean };
}

async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export const setup = {
  status: (claudePath: string | null) => invoke<SetupStatus>("setup_status", { claudePath }),
  /** Runs Anthropic's Claude Code installer; resolves with its last lines of output. */
  installClaude: () => invoke<string>("setup_install_claude"),
  /** Links ~/.local/bin/cs to the cs launcher inside the app (on Windows: adds its folder to the PATH). */
  linkPf: () => invoke<{ link: string; dir_on_path: boolean; added?: boolean }>("setup_link_cs"),
};

export async function openUrl(url: string): Promise<void> {
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}