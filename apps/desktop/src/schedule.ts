// Scheduled sessions (the desktop's scheduler, src-tauri/src/schedule.rs): a
// prompt starts an agent session at a set time, once or on a repeat, and the
// session closes once its agent has been idle for a while.

export type ScheduleState = "pending" | "running" | "done" | "failed";
export type Repeat = "once" | "daily" | "weekdays";

export interface Schedule {
  id: string;
  prompt: string;
  cwd: string;
  /** RFC 3339, UTC: the next start, or null for as soon as possible. */
  start_at: string | null;
  idle_minutes: number;
  repeat: Repeat;
  /** HH:MM on the Mac's clock, for a repeat. */
  time_of_day: string | null;
  state: ScheduleState;
  session_id: string | null;
  runs: number;
  created_at: string;
  note: string | null;
}

/** The scheduler's settings. */
export interface ScheduleSettings {
  enabled: boolean;
  default_idle_minutes: number;
  default_folder: string;
  max_running: number;
  /** Hours (0 to 23) between which sessions may start; both unset means any time. */
  window_from: number | null;
  window_to: number | null;
}

async function call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export const schedules = {
  list: () => call<Schedule[]>("schedule_list"),
  add: (prompt: string, cwd: string, startAt: string | null, idleMinutes: number, repeat: Repeat, timeOfDay: string | null) =>
    call<Schedule>("schedule_add", {
      prompt,
      cwd,
      start_at: startAt,
      idle_minutes: idleMinutes,
      repeat,
      time_of_day: timeOfDay,
    }),
  cancel: (id: string) => call<Schedule>("schedule_cancel", { id }),
  settings: () => call<ScheduleSettings>("schedule_settings"),
  saveSettings: (settings: ScheduleSettings) => call<ScheduleSettings>("schedule_settings_save", { settings }),
};
