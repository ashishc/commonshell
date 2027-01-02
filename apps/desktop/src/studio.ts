// Game Studio: games in ~/Games, each a game.toml that `gs` checks and the
// Unreal plugin builds from (see crates/cs-core/src/studio.rs). The settings
// form below is the spec's fields with their defaults (`gs schema`).

import { call } from "./api";
import { sessions, type SessionInfo } from "./sessions";

export type Step = string | number;
export type Spec = Record<string, unknown>;

export interface GameSummary {
  id: string;
  name: string;
  about: string;
  /** Seconds since 1970 when game.toml last changed. */
  changed: number;
}

export interface Change {
  at: string;
  by: "you" | "agent";
  path: Step[];
  from: unknown;
  to: unknown;
}

export interface Game {
  id: string;
  dir: string;
  name: string;
  about: string;
  spec: Spec;
  /** `gs check`: ok is null when gs couldn't run. */
  check: { ok: boolean | null; message: string };
  /** Fields the agent changed since you last looked. */
  marks: { path: Step[]; was: unknown }[];
  changes: Change[];
  unreal: { project: string | null };
}

export const studio = {
  games: () => call<{ root: string; games: GameSummary[] }>("studio_games"),
  game: (id: string) => call<Game>("studio_game", { id }),
  set: (id: string, path: Step[], value: unknown) => call<Game>("studio_set", { id, path, value }),
  seen: (id: string) => call<Game>("studio_seen", { id }),
  create: (name: string, template: string) => call<Game>("studio_new", { name, template }),
};

export const TEMPLATES = [
  { id: "shooter", label: "Arena shooter", about: "A walled square with cover, a rifle, a pistol and waves of enemies." },
  { id: "city", label: "Open-world city", about: "A street grid of buildings at golden hour. Walk or drive." },
  { id: "island", label: "Battle-royale island", about: "A big open island, scattered cover and a shrinking zone." },
] as const;

export type FieldKind =
  | { kind: "number"; unit?: string; min?: number; max?: number; step?: number; slider?: boolean }
  | { kind: "choice"; options: { value: string | boolean; label: string }[] }
  | { kind: "pair"; unit: string }
  | { kind: "color" }
  | { kind: "text" };

export type FieldDef = { key: string; label: string; hint?: string; default: unknown } & FieldKind;

export interface SectionDef {
  id: "world" | "player" | "weapon" | "enemies" | "look";
  label: string;
  fields: FieldDef[];
}

export const WEAPON_FIELDS: FieldDef[] = [
  { key: "name", label: "Name", kind: "text", default: "Weapon" },
  { key: "damage", label: "Damage", kind: "number", min: 1, max: 500, default: 25 },
  { key: "rate", label: "Shots a second", kind: "number", min: 0.1, max: 30, step: 0.1, default: 8 },
  { key: "mag", label: "Rounds", hint: "Shots before a reload", kind: "number", min: 1, max: 200, default: 30 },
  { key: "reload", label: "Reload", kind: "number", unit: "s", min: 0, max: 10, step: 0.1, default: 1.6 },
  { key: "range", label: "Range", kind: "number", unit: "m", min: 1, max: 2000, default: 120 },
  {
    key: "auto",
    label: "Fire",
    kind: "choice",
    options: [
      { value: true, label: "Automatic" },
      { value: false, label: "One per click" },
    ],
    default: true,
  },
  { key: "spread", label: "Spread", hint: "Random aim error", kind: "number", unit: "°", min: 0, max: 20, step: 0.1, default: 0.6 },
];

export const SECTIONS: SectionDef[] = [
  {
    id: "world",
    label: "World",
    fields: [
      { key: "size", label: "Size", hint: "Width by depth", kind: "pair", unit: "m", default: [60, 60] },
      { key: "time", label: "Time of day", hint: "Sets the sun", kind: "number", unit: "h", min: 0, max: 24, step: 0.25, slider: true, default: 15.5 },
      { key: "fog", label: "Fog", hint: "How far you can see. 0 is none.", kind: "number", unit: "m", min: 0, max: 5000, default: 0 },
      { key: "ground", label: "Ground", kind: "color", default: "#6f7377" },
    ],
  },
  {
    id: "player",
    label: "Player",
    fields: [
      { key: "health", label: "Health", kind: "number", min: 1, max: 1000, default: 100 },
      { key: "speed", label: "Run speed", kind: "number", unit: "m/s", min: 1, max: 20, step: 0.5, slider: true, default: 6 },
      { key: "sprint", label: "Sprint", hint: "Times faster while holding Shift", kind: "number", unit: "×", min: 1, max: 4, step: 0.1, default: 1.6 },
      { key: "jump", label: "Jump", kind: "number", unit: "m", min: 0, max: 5, step: 0.1, default: 1.2 },
      {
        key: "view",
        label: "Camera",
        kind: "choice",
        options: [
          { value: "first", label: "First person" },
          { value: "third", label: "Third person" },
        ],
        default: "first",
      },
    ],
  },
  { id: "weapon", label: "Weapons", fields: WEAPON_FIELDS },
  {
    id: "enemies",
    label: "Enemies",
    fields: [
      { key: "count", label: "Number of enemies", kind: "number", min: 0, max: 100, default: 6 },
      { key: "health", label: "Health", kind: "number", min: 1, max: 1000, default: 60 },
      { key: "speed", label: "Run speed", hint: "How fast they chase you", kind: "number", unit: "m/s", min: 0, max: 15, step: 0.5, slider: true, default: 3 },
      { key: "damage", label: "Damage", hint: "Per hit on the player", kind: "number", min: 0, max: 200, default: 8 },
      { key: "reach", label: "Reach", hint: "How close before they hit", kind: "number", unit: "m", min: 0.5, max: 10, step: 0.1, default: 1.6 },
      { key: "respawn", label: "Come back after", hint: "0 is never", kind: "number", unit: "s", min: 0, max: 60, step: 0.5, default: 3 },
      { key: "win", label: "Win after", hint: "0 is endless", kind: "number", unit: "kills", min: 0, max: 1000, default: 0 },
    ],
  },
  {
    id: "look",
    label: "Look",
    fields: [
      {
        key: "look",
        label: "Graphics",
        hint: "Auto: phone look on Android and iPhone, laptop look elsewhere",
        kind: "choice",
        options: [
          { value: "auto", label: "Auto" },
          { value: "phone", label: "Phone" },
          { value: "laptop", label: "Laptop" },
          { value: "max", label: "Max" },
        ],
        default: "auto",
      },
    ],
  },
];

/** Where a section's field lives in the spec (`look` is top level). */
export function fieldPath(section: SectionDef["id"], key: string, weapon?: number): Step[] {
  if (section === "look") return [key];
  if (section === "weapon") return ["weapon", weapon ?? 0, key];
  return [section, key];
}

export function valueAt(spec: Spec, path: Step[]): unknown {
  let v: unknown = spec;
  for (const s of path) {
    if (v == null || typeof v !== "object") return undefined;
    v = (v as Record<string | number, unknown>)[s];
  }
  return v;
}

export const samePath = (a: Step[], b: Step[]): boolean => a.length === b.length && a.every((s, i) => s === b[i]);

/** "15.5" → "15:30". */
export function clock(hours: number): string {
  const h = Math.floor(hours) % 24;
  const m = Math.round((hours - Math.floor(hours)) * 60);
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
}

export function show(v: unknown): string {
  if (Array.isArray(v)) return v.join(" × ");
  if (v === true) return "yes";
  if (v === false) return "no";
  if (v == null) return "not set";
  return String(v);
}

/** A change in plain words: "Enemies · run speed". */
export function changeLabel(path: Step[]): string {
  const [first, ...rest] = path;
  const section = SECTIONS.find((s) => s.id === first);
  if (!section) return path.join(" · ");
  if (section.id === "weapon") {
    const field = WEAPON_FIELDS.find((f) => f.key === rest[1]);
    return `Weapon ${Number(rest[0]) + 1}${field ? ` · ${field.label.toLowerCase()}` : rest[1] ? ` · ${rest[1]}` : ""}`;
  }
  const field = section.fields.find((f) => f.key === rest[0]);
  return `${section.label}${field ? ` · ${field.label.toLowerCase()}` : rest.length ? ` · ${rest.join(" ")}` : ""}`;
}

const SESSION_KEY = "cs.studio.sessions";

/**
 * Sends a request to the agent working on this game: the game's open agent
 * session when there is one, else a new one in the game's folder.
 */
export async function ask(game: Game, text: string): Promise<SessionInfo> {
  const saved: Record<string, string> = JSON.parse(localStorage.getItem(SESSION_KEY) ?? "{}");
  const list = (await sessions.list()).sessions;
  let session = list.find((s) => s.id === saved[game.id] && s.status !== "exited");
  if (!session) {
    session = await sessions.createAgent(game.dir);
    saved[game.id] = session.id;
    localStorage.setItem(SESSION_KEY, JSON.stringify(saved));
    const started = Date.now();
    for (;;) {
      const s = (await sessions.list()).sessions.find((x) => x.id === session!.id);
      if (s && (s.status === "ready" || s.status === "busy" || s.status === "waiting")) break;
      if (!s || s.status === "exited") throw new Error("The agent session closed before it started.");
      if (Date.now() - started > 120_000) throw new Error("The agent took more than two minutes to start.");
      await new Promise((r) => setTimeout(r, 1000));
    }
  }
  await sessions.send(
    session.id,
    `Game Studio request for the game in this folder: ${text}\n\nChange game.toml (run \`gs schema\` for its fields), then run \`gs check\` and fix what it reports.`,
  );
  return session;
}
