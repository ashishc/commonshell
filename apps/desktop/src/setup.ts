// What Commonshell needs on this Mac (desktop only). Mirrors
// apps/desktop/src-tauri/src/setup.rs; keep in sync.

import { sessionsAvailable } from "./sessions";

export const setupAvailable = sessionsAvailable;

export interface SetupStatus {
  macos: { name?: "Linux"; version: string; supported: boolean; minimum: number };
  claude: { found: boolean; path?: string; version?: string | null; installer: string };
  /** Kiro CLI, optional: tabs can run it instead of Claude Code. */
  kiro?: { found: boolean; path?: string; version?: string | null; signed_in?: boolean };
  chrome: { found: boolean; path?: string | null };
  docker: { found: boolean; path?: string; running: boolean };
  /** `off`: turned off with `pf agent off memory_graph`; learnings stay local. */
  memory_graph: { up: boolean; off?: boolean; url?: string };
  pf: { launcher: string; bundled: boolean; on_path: boolean };
}

async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export const setup = {
  status: (claudePath: string | null) => invoke<SetupStatus>("setup_status", { claudePath }),
  /** Runs Anthropic's Claude Code installer; resolves with its last lines of output. */
  installClaude: () => invoke<string>("setup_install_claude"),
  /** Links ~/.local/bin/pf to the pf launcher inside the app. */
  linkPf: () => invoke<{ link: string; dir_on_path: boolean }>("setup_link_pf"),
};

export async function openUrl(url: string): Promise<void> {
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}