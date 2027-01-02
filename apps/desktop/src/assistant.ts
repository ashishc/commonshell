// CSPA, the assistant (src-tauri/src/assistant.rs): the person's projects, the
// cards waiting for them, what's new, and one chat for all of it.

import { useEffect, useState } from "react";

export type ProjectState = "working" | "waiting" | "needs_you" | "paused" | "stalled" | "done";

export interface Project {
  id: string;
  title: string;
  goal: string;
  limits: string;
  folder: string;
  branch: string;
  state: ProjectState;
  /** What is happening now, in one line. */
  headline: string;
  session: string | null;
  /** A worker's turn is running. */
  busy: boolean;
  wake_at: number | null;
  done: number;
  total: number;
}

export interface Step {
  id: string;
  title: string;
  done_means: string;
  owner: "worker" | "you";
  state: "todo" | "now" | "check" | "done" | "skipped";
  /** Not in the first plan. */
  added: boolean;
  proof: string;
  link: string;
  /** Why it was reopened. */
  reason: string;
  started_at: number | null;
  done_at: number | null;
}

export interface Decision {
  id: string;
  project: string;
  kind: "gate" | "question" | "drop_step" | "stuck" | "budget" | "yours";
  question: string;
  why: string;
  /** For a gate: exactly what would run. */
  detail: string;
  options: string[];
  recommended: number;
  answer: string | null;
  answered_at: number | null;
}

export interface Fact {
  id: number;
  project: string;
  what: string;
}

export interface Message {
  id: number;
  project: string | null;
  who: "you" | "cspa";
  text: string;
  details: string;
  /** Projects to pick from, when it isn't clear which one was meant. */
  choices: string[];
  at: number;
}

export interface Overview {
  projects: Project[];
  decisions: Decision[];
  news: Fact[];
  more_news: number;
  messages: Message[];
}

export interface ProjectDetail {
  project: Project;
  steps: Step[];
  answers: Decision[];
}

async function call<T>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>("assistant", { name, args });
}

export const assistant = {
  overview: () => call<Overview>("overview"),
  project: (id: string) => call<ProjectDetail>("project", { id }),
  say: (text: string, project: string | null, card: string | null) => call<{ message: number }>("say", { text, project, card }),
  answer: (id: string, answer: string) => call("answer", { id, answer }),
  addProject: (title: string, goal: string, limits: string, folder: string) => call<{ id: string }>("add_project", { title, goal, limits, folder }),
  addStep: (project: string, title: string) => call("add_step", { project, title, done_means: "" }),
  orderSteps: (project: string, ids: string[]) => call("order_steps", { project, ids }),
  setStep: (id: string, state: "done" | "skipped" | "todo", reason = "") => call("set_step", { id, state, reason }),
  pause: (id: string, paused: boolean) => call(paused ? "pause" : "resume", { id }),
  remove: (id: string) => call("remove", { id }),
  pick: (message: number, project: string) => call("pick", { message, project }),
  seen: (facts: number[], decisions: string[]) => call("seen", { facts, decisions }),
  knew: (fact: number) => call("knew", { fact }),
  more: (fact: number) => call("more", { fact }),
};

/** Runs `f` when the assistant changes: told by the Mac, and looked up on the phone. */
export function onChange(f: () => void, phone: boolean): () => void {
  const timer = setInterval(() => document.visibilityState === "visible" && f(), phone ? 5_000 : 30_000);
  let off: (() => void) | undefined;
  let gone = false;
  if (!phone)
    void import("@tauri-apps/api/event")
      .then((e) => e.listen("assistant", f))
      .then((un) => (gone ? un() : (off = un)))
      .catch(() => {});
  return () => {
    gone = true;
    clearInterval(timer);
    off?.();
  };
}

/** How many cards wait for the person, for the button that opens the assistant. */
export function useWaiting(phone: boolean): number {
  const [n, setN] = useState(0);
  useEffect(() => {
    const look = () => void assistant.overview().then((v) => setN(v.decisions.length), () => {});
    look();
    return onChange(look, phone);
  }, [phone]);
  return n;
}

/** The checklist as it's read: the person's own, what's being done, what's next, what's finished. */
export function parts(steps: readonly Step[]): { yours: Step[]; now: Step[]; next: Step[]; done: Step[] } {
  const open = steps.filter((s) => s.state !== "done" && s.state !== "skipped");
  const working = (s: Step) => s.state === "now" || s.state === "check";
  return {
    yours: open.filter((s) => s.owner === "you"),
    now: open.filter((s) => s.owner !== "you" && working(s)),
    next: open.filter((s) => s.owner !== "you" && !working(s)),
    done: steps.filter((s) => s.state === "done" || s.state === "skipped"),
  };
}

/** All step ids with `id` moved in front of `before` (to the end when null). */
export function moved(steps: readonly Step[], id: string, before: string | null): string[] {
  const rest = steps.map((s) => s.id).filter((s) => s !== id);
  const at = before === null ? -1 : rest.indexOf(before);
  if (at < 0) return [...rest, id];
  return [...rest.slice(0, at), id, ...rest.slice(at)];
}

/**
 * The news on screen. Lines stay until the person deals with them, though the
 * Mac counts them as seen: a line must not vanish while it's being read. Never
 * more than three.
 */
export function holdNews(held: readonly Fact[], fresh: readonly Fact[]): Fact[] {
  const extra = fresh.filter((f) => !held.some((h) => h.id === f.id));
  return [...held, ...extra].slice(0, 3);
}

export function ago(from: number, now: number): string {
  const min = Math.max(0, Math.round((now - from) / 60));
  if (min < 60) return `${min} min`;
  return min < 48 * 60 ? `${Math.round(min / 60)} h` : `${Math.round(min / 1440)} days`;
}

/** One project's line under its name. */
export function line(p: Project): string {
  if (p.state === "paused") return "Paused";
  const at = p.state === "waiting" && p.wake_at ? new Date(p.wake_at * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : "";
  if (at) return p.headline ? `${p.headline} · looks again at ${at}` : `Looks again at ${at}`;
  return p.headline || (p.busy ? "Working" : "Starting");
}

const CARD_KEY = "cs.assistant.card";

/** The card or project a tapped notification opens, once. */
export function takeCard(): string | null {
  try {
    const card = localStorage.getItem(CARD_KEY);
    localStorage.removeItem(CARD_KEY);
    return card;
  } catch {
    return null;
  }
}
