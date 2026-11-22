// Usage counts the Mac app sends to Analite (src-tauri/src/telemetry.rs). Always on:
// there is no switch. The app only reports counts and fixed values, never what
// someone typed or any file, project or session name.

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
}

/** Records that a panel was opened. Never throws: counting must not break the screen. */
export function telemetryPanel(panel: "settings" | "knowledge" | "team"): void {
  call<void>("telemetry_panel", { panel }).catch(() => {});
}
