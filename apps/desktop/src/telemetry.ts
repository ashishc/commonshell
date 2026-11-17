// Usage counts the Mac app may send to Analite (src-tauri/src/telemetry.rs).
// Nothing is sent until the person says yes. The app only reports counts and
// fixed values, never what they typed or any file, project or session name.

export interface TelemetryStatus {
  /** Counts are recorded and sent. On unless the person switched them off. */
  enabled: boolean;
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
}

export const telemetryStatus = (): Promise<TelemetryStatus> => call<TelemetryStatus>("telemetry_status");

export const telemetrySet = (enabled: boolean): Promise<void> => call<void>("telemetry_set", { enabled });

/** Records that a panel was opened. Never throws: counting must not break the screen. */
export function telemetryPanel(panel: "settings" | "knowledge" | "team"): void {
  call<void>("telemetry_panel", { panel }).catch(() => {});
}
