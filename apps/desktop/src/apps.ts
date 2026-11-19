// Commonshell's screens other than a session, listed once for every surface:
// the desktop's Tools menu and the phone's Apps tab both read this list. Each
// surface maps every id to how it opens there (a `Record<AppId, …>`), so an
// app added here doesn't build until it opens on the desktop and the phone.

import { Brain, Clock, Coins, FileCode2, ListChecks, Settings, Users, type LucideIcon } from "lucide-react";

export type AppId = "projects" | "schedule" | "memory" | "team" | "files" | "usage" | "settings";

export interface AppInfo {
  id: AppId;
  label: string;
  /** What it is for, in a few words. */
  hint: string;
  icon: LucideIcon;
  /** Desktop: listed in the title bar's Tools menu (the others have buttons of their own). */
  tools?: boolean;
  /** Phone: a bottom tab of its own instead of a tile in Apps. */
  tab?: boolean;
}

export const APPS: readonly AppInfo[] = [
  { id: "projects", label: "Projects", hint: "Track each project's tasks", icon: ListChecks, tools: true, tab: true },
  { id: "schedule", label: "Schedule", hint: "Run a session later or repeatedly", icon: Clock, tools: true },
  { id: "memory", label: "Memory", hint: "What your agents learned", icon: Brain, tools: true },
  { id: "team", label: "Team", hint: "Share learnings with your team", icon: Users, tools: true },
  { id: "files", label: "Files", hint: "Files in this session's folder", icon: FileCode2 },
  { id: "usage", label: "Usage", hint: "Tokens used and saved", icon: Coins },
  { id: "settings", label: "Settings", hint: "How Commonshell and Claude run", icon: Settings },
];

export const app = (id: AppId): AppInfo => APPS.find((a) => a.id === id) as AppInfo;
