// Usage counts the Mac app can send to Analite (src-tauri/src/telemetry.rs). Off until
// the person turns them on in Settings → General → Privacy. The app only reports counts and fixed values, never what
// someone typed or any file, project or session name.

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
}

/** Whether the person turned usage counts on. */
export const telemetryEnabled = (): Promise<boolean> => call<boolean>("telemetry_enabled");
export const setTelemetry = (on: boolean): Promise<void> => call<void>("telemetry_set", { on });

/** Records that a panel was opened. Never throws: counting must not break the screen. */
export function telemetryPanel(panel: "settings" | "knowledge" | "team"): void {
  call<void>("telemetry_panel", { panel }).catch(() => {});
}
