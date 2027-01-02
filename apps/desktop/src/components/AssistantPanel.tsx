import { ArrowUp, Check, ChevronDown, ChevronRight, GripVertical, Plus, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  ago,
  assistant,
  holdNews,
  line,
  moved,
  onChange,
  parts,
  takeCard,
  type Decision,
  type Fact,
  type Message,
  type Overview,
  type Project,
  type ProjectDetail,
  type Step,
} from "../assistant";
import { sessions } from "../sessions";
import { openExternal } from "./Markdown";

// CSPA's one window, the same on the Mac and the phone: what needs the person,
// then their projects (a checklist opens under its line), then the chat.
// Nothing here tells the person about progress; the list just shows it.

const T = {
  base: "text-[length:calc(14.5px*var(--cs-text,1))]",
  small: "text-[length:calc(12.5px*var(--cs-text,1))]",
};
const BUTTON = `min-h-9 rounded-lg border border-line-strong px-3 ${T.small} font-medium text-fg hover:bg-raised active:bg-raised disabled:opacity-50`;
const PRIMARY = `min-h-9 rounded-lg bg-accent px-3.5 ${T.small} font-semibold text-accent-fg active:opacity-80 disabled:opacity-50`;
const INPUT = `w-full rounded-lg border border-line-strong bg-canvas px-3 py-2 ${T.base} text-fg placeholder:text-subtle`;

const now = () => Date.now() / 1000;

export function AssistantPanel(props: { phone?: boolean; onSession?: (id: string) => void }): React.JSX.Element {
  const phone = !!props.phone;
  const [view, setView] = useState<Overview | null>(null);
  /** What someone asked for that failed: it stays until they close it. */
  const [failure, setError] = useState<string | null>(null);
  /** The Mac can't be reached: gone with the next answer. */
  const [offline, setOffline] = useState<string | null>(null);
  const error = failure ?? offline;
  const [news, setNews] = useState<Fact[]>([]);
  const [open, setOpen] = useState<string | null>(null);
  /** The card the composer answers, or the project it writes to. */
  const [card, setCard] = useState<string | null>(null);
  const [chip, setChip] = useState<string | null>(null);
  const [focus, setFocus] = useState<string | null>(takeCard);
  const [adding, setAdding] = useState(false);
  const [sending, setSending] = useState<string | null>(null);
  const end = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);

  const load = useCallback(
    () =>
      assistant.overview().then(
        (v) => {
          setView(v);
          setNews((held) => holdNews(held, v.news));
          setOffline(null);
        },
        (e) => setOffline(String(e)),
      ),
    [],
  );
  useEffect(() => {
    void load();
    return onChange(() => void load(), phone);
  }, [load, phone]);

  /** Runs a call, then shows what it changed. */
  const act = useCallback(
    async (f: () => Promise<unknown>): Promise<boolean> => {
      try {
        await f();
        setError(null);
        await load();
        return true;
      } catch (e) {
        setError(String(e));
        return false;
      }
    },
    [load],
  );

  // A tapped notification: its card is on top already; a project opens.
  useEffect(() => {
    if (!view || !focus) return;
    if (view.projects.some((p) => p.id === focus)) setOpen(focus);
    setFocus(null);
  }, [view, focus]);

  // What was on screen while the person was here counts as seen, so it isn't
  // notified or told again. Not when the window is only open in the background.
  const facts = news.map((f) => f.id).join();
  const cards = (view?.decisions ?? []).map((d) => d.id).join();
  useEffect(() => {
    if (!facts && !cards) return;
    const told = { done: false };
    const look = () => {
      if (told.done || document.visibilityState !== "visible" || !document.hasFocus()) return;
      told.done = true;
      assistant.seen(facts ? facts.split(",").map(Number) : [], cards ? cards.split(",") : []).catch(() => (told.done = false));
    };
    const t = setInterval(look, 1500);
    return () => clearInterval(t);
  }, [facts, cards]);

  const send = async (text: string) => {
    setSending(text);
    setTimeout(() => end.current?.scrollIntoView({ block: "end" }), 0);
    const ok = await act(() => assistant.say(text, chip, card));
    setSending(null);
    if (ok) setCard(null);
    setTimeout(() => end.current?.scrollIntoView({ block: "end" }), 50);
    return ok;
  };

  const title = (id: string | null) => view?.projects.find((p) => p.id === id)?.title ?? "";
  if (!view)
    return (
      <div data-testid="assistant" className={`px-5 py-10 text-center ${T.base} text-subtle`}>
        {error ? (
          <>
            <p role="alert">{error}</p>
            <button type="button" className={`${BUTTON} mt-3`} onClick={() => void load()}>
              Try again
            </button>
          </>
        ) : (
          "Loading"
        )}
      </div>
    );

  const empty = view.projects.length === 0 && view.messages.length === 0;
  const answering = view.decisions.find((d) => d.id === card);
  return (
    <div data-testid="assistant" className="flex h-full flex-col bg-canvas text-fg">
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex w-full max-w-2xl flex-col gap-5 px-4 pt-4 pb-4">
          {error && (
            <p role="alert" data-testid="assistant-error" className={`flex items-start justify-between gap-3 rounded-lg bg-danger-soft px-3 py-2 ${T.small} text-danger`}>
              {error}
              <button type="button" aria-label="Dismiss"
                onClick={() => {
                  setError(null);
                  setOffline(null);
                }}
             >
                <X size={15} />
              </button>
            </p>
          )}

          {view.decisions.length > 0 && (
            <section aria-label="Needs you" className="flex flex-col gap-2.5">
              {view.decisions.map((d) => (
                <Card
                  key={d.id}
                  card={d}
                  project={title(d.project)}
                  onAnswer={(a) => act(() => assistant.answer(d.id, a))}
                  onOwnWords={
                    d.kind === "question" || d.kind === "stuck"
                      ? () => {
                          setCard(d.id);
                          input.current?.focus();
                        }
                      : undefined
                  }
                />
              ))}
            </section>
          )}

          {news.length > 0 && (
            <section aria-label="What's new" data-testid="assistant-news" className="flex flex-col gap-1">
              {news.map((f) => (
                <div key={f.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-1">
                  <p className={`min-w-0 flex-1 basis-56 ${T.base}`}>
                    <span className="text-subtle">{title(f.project)}: </span>
                    {f.what}
                  </p>
                  <span className="flex gap-3">
                    <button
                      type="button"
                      className={`min-h-9 ${T.small} text-subtle hover:text-fg`}
                      onClick={() => {
                        setNews((l) => l.filter((x) => x.id !== f.id));
                        void act(() => assistant.knew(f.id));
                      }}
                    >
                      Knew that
                    </button>
                    <button
                      type="button"
                      className={`min-h-9 ${T.small} font-medium text-accent-ink`}
                      onClick={() => {
                        setNews((l) => l.filter((x) => x.id !== f.id));
                        setOpen(f.project);
                        void act(() => assistant.more(f.id));
                      }}
                    >
                      Tell me more
                    </button>
                  </span>
                </div>
              ))}
              {view.more_news > 0 && (
                <button
                  type="button"
                  className={`min-h-9 self-start ${T.small} text-subtle hover:text-fg`}
                  onClick={() => {
                    const shown = news.map((f) => f.id);
                    setNews([]);
                    void act(() => assistant.seen(shown, []));
                  }}
                >
                  {view.more_news} more
                </button>
              )}
            </section>
          )}

          {view.projects.length > 0 && (
            <section aria-label="Projects" className="overflow-hidden rounded-2xl border border-line bg-surface">
              {view.projects.map((p) => (
                <ProjectLine
                  key={p.id}
                  project={p}
                  open={open === p.id}
                  phone={phone}
                  // Any change on the Mac reloads the overview, and with it this list.
                  version={view}
                  onToggle={() => {
                    setOpen((o) => (o === p.id ? null : p.id));
                    setChip(open === p.id ? null : p.id);
                  }}
                  act={act}
                  onSession={props.onSession}
                />
              ))}
            </section>
          )}

          {empty && !adding && (
            <div data-testid="assistant-empty" className="flex flex-col gap-2 py-8">
              <h2 className="text-[length:calc(20px*var(--cs-text,1))] font-semibold">What do you want done?</h2>
              <p className={`max-w-prose ${T.base} text-dim`}>
                Say it below. It gets planned, built and checked. You're asked before anything is merged, paid for or published.
              </p>
            </div>
          )}
          {adding ? (
            <NewProject
              onCancel={() => setAdding(false)}
              onAdd={async (...a) => {
                if (await act(() => assistant.addProject(...a))) setAdding(false);
              }}
            />
          ) : (
            <button type="button" data-testid="assistant-new" onClick={() => setAdding(true)} className={`flex min-h-9 items-center gap-1.5 self-start ${T.small} text-subtle hover:text-fg`}>
              <Plus size={15} /> New project
            </button>
          )}

          {(view.messages.length > 0 || sending) && (
            <section aria-label="Chat" className="flex flex-col gap-2.5">
              {view.messages.map((m) => (
                <Bubble key={m.id} message={m} title={title} last={m === view.messages[view.messages.length - 1]} onPick={(p) => void act(() => assistant.pick(m.id, p))} />
              ))}
              {sending && (
                <>
                  <p className={`max-w-[85%] self-end rounded-2xl bg-raised px-3.5 py-2 whitespace-pre-wrap opacity-60 ${T.base}`}>{sending}</p>
                  <p aria-live="polite" className={`${T.small} text-subtle`}>
                    Reading
                  </p>
                </>
              )}
            </section>
          )}
          <div ref={end} />
        </div>
      </div>
      <Composer
        inputRef={input}
        busy={sending !== null}
        label={answering ? answering.question : title(chip)}
        onClear={() => {
          setCard(null);
          setChip(null);
        }}
        onSend={send}
      />
    </div>
  );
}

function Card(props: { card: Decision; project: string; onAnswer: (answer: string) => Promise<boolean>; onOwnWords?: () => void }): React.JSX.Element {
  const d = props.card;
  const [busy, setBusy] = useState(false);
  const exact = d.kind === "gate" && d.detail;
  return (
    <article data-testid="assistant-card" className="flex flex-col gap-2 rounded-2xl border border-accent/60 bg-surface px-4 py-3.5">
      <p className={`${T.small} font-medium text-accent-ink`}>{props.project}</p>
      <h3 className="text-[length:calc(16px*var(--cs-text,1))] leading-snug font-semibold [overflow-wrap:anywhere]">{d.question}</h3>
      {d.why && <p className={`${T.base} text-dim [overflow-wrap:anywhere]`}>{d.why}</p>}
      {exact && (
        <details className={T.small}>
          <summary className="min-h-7 cursor-pointer text-subtle">Exactly what runs</summary>
          <pre className="mt-1 max-h-48 overflow-auto rounded-lg bg-canvas px-3 py-2 font-mono whitespace-pre-wrap [overflow-wrap:anywhere]">{d.detail}</pre>
        </details>
      )}
      <div className="flex flex-wrap gap-2 pt-0.5">
        {d.options.map((o, i) => (
          <button
            key={o}
            type="button"
            disabled={busy}
            className={i === d.recommended ? PRIMARY : BUTTON}
            onClick={() => {
              setBusy(true);
              void props.onAnswer(o).then(() => setBusy(false));
            }}
          >
            {o}
          </button>
        ))}
        {props.onOwnWords && (
          <button type="button" className={`min-h-9 px-1 ${T.small} text-subtle hover:text-fg`} onClick={props.onOwnWords}>
            Something else
          </button>
        )}
      </div>
    </article>
  );
}

type Act = (f: () => Promise<unknown>) => Promise<boolean>;

const DOT: Record<Project["state"], string> = {
  working: "bg-ok/60",
  waiting: "bg-subtle/60",
  needs_you: "bg-accent ring-[3px] ring-accent/30",
  paused: "bg-subtle/40",
  stalled: "bg-danger",
  done: "bg-ok",
};

function ProjectLine(props: { project: Project; open: boolean; phone: boolean; version: Overview; onToggle: () => void; act: Act; onSession?: (id: string) => void }): React.JSX.Element {
  const p = props.project;
  return (
    <div data-testid="assistant-project" className="border-t border-line first:border-t-0">
      <button type="button" aria-expanded={props.open} onClick={props.onToggle} className="flex min-h-14 w-full items-center gap-3 px-4 py-2.5 text-left hover:bg-raised/50">
        <span aria-hidden="true" className={`size-2 shrink-0 rounded-full ${p.busy ? "cs-working bg-accent" : DOT[p.state]}`} />
        <span className="min-w-0 flex-1">
          <span className={`block truncate font-semibold ${T.base}`}>{p.title}</span>
          <span className={`block truncate ${T.small} text-dim`}>{line(p)}</span>
        </span>
        {p.total > 0 && (
          <span className={`shrink-0 ${T.small} text-dim tabular-nums`}>
            {p.done} of {p.total}
          </span>
        )}
      </button>
      {props.open && <Checklist id={p.id} phone={props.phone} version={props.version} act={props.act} onSession={props.onSession} />}
    </div>
  );
}

function Checklist(props: { id: string; phone: boolean; version: Overview; act: Act; onSession?: (id: string) => void }): React.JSX.Element {
  const [d, setD] = useState<ProjectDetail | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [showDone, setShowDone] = useState(false);
  const [step, setStep] = useState<string | null>(null);
  const [undo, setUndo] = useState<{ id: string; text: string } | null>(null);
  const [adding, setAdding] = useState("");
  const [removing, setRemoving] = useState(false);
  const [dragged, setDragged] = useState<string | null>(null);
  const top = useRef<HTMLDivElement>(null);
  const loaded = d !== null;
  // Opened near the bottom, the list would be under the box you write in.
  useEffect(() => {
    if (loaded) top.current?.scrollIntoView({ block: "nearest" });
  }, [loaded]);
  const { id, act, version } = props;
  useEffect(() => {
    let here = true;
    assistant.project(id).then(
      (v) => here && (setD(v), setFailed(null)),
      (e) => here && setFailed(String(e)),
    );
    return () => {
      here = false;
    };
  }, [id, version]);
  useEffect(() => {
    if (!undo) return;
    const t = setTimeout(() => setUndo(null), 5000);
    return () => clearTimeout(t);
  }, [undo]);

  if (!d) return <p className={`px-4 pb-4 pl-9 ${T.small} ${failed ? "text-danger" : "text-subtle"}`}>{failed ?? "Loading"}</p>;
  const { yours, now: doing, next, done } = parts(d.steps);
  const close = (s: Step, state: "done" | "skipped") => {
    setStep(null);
    void act(() => assistant.setStep(s.id, state)).then((ok) => ok && setUndo({ id: s.id, text: state === "done" ? "Ticked" : "Skipped" }));
  };
  const reorder = (stepId: string, before: string | null) => void act(() => assistant.orderSteps(id, moved(d.steps, stepId, before)));
  const row = (s: Step, drag = false) => (
    <StepRow
      key={s.id}
      step={s}
      open={step === s.id}
      onToggle={() => setStep((o) => (o === s.id ? null : s.id))}
      onClose={close}
      onReopen={(why) => {
        setStep(null);
        void act(() => assistant.setStep(s.id, "todo", why));
      }}
      onFirst={drag && next[0]?.id !== s.id ? () => reorder(s.id, next[0].id) : undefined}
      drag={
        drag && !props.phone && next.length > 1
          ? {
              draggable: true,
              onDragStart: (e) => {
                e.dataTransfer.effectAllowed = "move";
                setDragged(s.id);
              },
              onDragEnd: () => setDragged(null),
              onDragOver: (e) => dragged && e.preventDefault(),
              onDrop: (e) => {
                e.preventDefault();
                if (dragged && dragged !== s.id) reorder(dragged, s.id);
                setDragged(null);
              },
            }
          : undefined
      }
    />
  );
  const session = d.project.session;
  return (
    <div ref={top} data-testid="assistant-checklist" className="flex flex-col px-4 pb-3">
      {d.steps.length === 0 && <p className={`py-2 pl-5 ${T.small} text-subtle`}>The plan comes first. It takes a few minutes.</p>}
      {yours.map((s) => row(s))}
      {doing.map((s) => row(s))}
      {next.map((s) => row(s, true))}
      {done.length > 0 && (
        <button type="button" aria-expanded={showDone} onClick={() => setShowDone((v) => !v)} className={`flex min-h-10 items-center gap-1.5 pl-0.5 ${T.small} text-subtle hover:text-fg`}>
          {showDone ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
          {done.length} done
        </button>
      )}
      {showDone && done.map((s) => row(s))}
      {undo && (
        <p role="status" className={`flex items-center justify-between rounded-lg bg-raised px-3 py-1.5 ${T.small}`}>
          {undo.text}
          <button
            type="button"
            className="min-h-8 font-semibold text-accent-ink"
            onClick={() => {
              const s = undo.id;
              setUndo(null);
              void act(() => assistant.setStep(s, "todo"));
            }}
          >
            Undo
          </button>
        </p>
      )}
      <form
        className="pt-2"
        onSubmit={(e) => {
          e.preventDefault();
          const title = adding.trim();
          if (title) void act(() => assistant.addStep(id, title)).then((ok) => ok && setAdding(""));
        }}
      >
        <input aria-label="Add a step" placeholder="Add a step" maxLength={60} value={adding} onChange={(e) => setAdding(e.target.value)} className={INPUT} />
      </form>
      <div className="flex flex-wrap items-center gap-2 pt-2.5">
        {removing ? (
          <>
            <span className={`${T.small} text-dim`}>Remove this project? Its code and branch stay.</span>
            <button type="button" className={BUTTON} onClick={() => void act(() => assistant.remove(id))}>
              Remove
            </button>
            <button type="button" className={BUTTON} onClick={() => setRemoving(false)}>
              Keep
            </button>
          </>
        ) : (
          <>
            {d.project.state !== "done" && (
              <button type="button" className={BUTTON} onClick={() => void act(() => assistant.pause(id, d.project.state !== "paused"))}>
                {d.project.state === "paused" ? "Resume" : "Pause"}
              </button>
            )}
            {session && props.onSession && (
              <button type="button" className={BUTTON} onClick={() => props.onSession?.(session)}>
                Watch it work
              </button>
            )}
            <button type="button" className={`min-h-9 px-1 ${T.small} text-subtle hover:text-fg`} onClick={() => setRemoving(true)}>
              Remove
            </button>
          </>
        )}
      </div>
    </div>
  );
}

function StepRow(props: {
  step: Step;
  open: boolean;
  onToggle: () => void;
  onClose: (s: Step, state: "done" | "skipped") => void;
  onReopen: (why: string) => void;
  onFirst?: () => void;
  drag?: React.HTMLAttributes<HTMLDivElement>;
}): React.JSX.Element {
  const s = props.step;
  const [wrong, setWrong] = useState<string | null>(null);
  const done = s.state === "done" || s.state === "skipped";
  const doing = s.state === "now" || s.state === "check";
  const note = s.state === "check" ? "Being checked" : s.state === "now" ? `Now${s.started_at ? ` · ${ago(s.started_at, now())}` : ""}` : s.state === "skipped" ? "Skipped" : s.reason ? `Reopened: ${s.reason}` : "";
  return (
    <div data-testid="assistant-step" data-state={s.state} {...props.drag} className="group">
      <button type="button" aria-expanded={props.open} onClick={props.onToggle} className="flex min-h-11 w-full items-center gap-3 rounded-lg py-1.5 text-left">
        <span
          aria-hidden="true"
          className={`grid size-[18px] shrink-0 place-items-center border-2 ${
            done ? "border-transparent text-ok" : s.owner === "you" ? "rounded-[5px] border-accent" : doing ? "rounded-full border-accent" : "rounded-full border-line-strong"
          }`}
        >
          {s.state === "done" && <Check size={16} strokeWidth={3} />}
          {s.state === "skipped" && <X size={14} className="text-subtle" />}
          {doing && s.owner !== "you" && <span className="size-2 rounded-full bg-accent" />}
        </span>
        <span className="min-w-0 flex-1">
          <span className={`block ${T.base} [overflow-wrap:anywhere] ${done ? "text-dim" : ""}`}>{s.title}</span>
          {note && <span className={`block ${T.small} text-subtle [overflow-wrap:anywhere]`}>{note}</span>}
        </span>
        {s.owner === "you" && !done && <span className={`shrink-0 rounded-md border border-accent px-1.5 ${T.small} text-accent-ink`}>You</span>}
        {s.added && s.owner !== "you" && !done && <span className={`shrink-0 rounded-md border border-line-strong px-1.5 ${T.small} text-subtle`}>Added</span>}
        {props.drag && <GripVertical size={15} className="shrink-0 cursor-grab text-subtle opacity-0 group-hover:opacity-100" />}
      </button>
      {props.open && (
        <div className={`mb-2 ml-[30px] flex flex-col gap-2 rounded-xl bg-raised px-3.5 py-3 ${T.small}`}>
          <p className="[overflow-wrap:anywhere]">{done ? s.proof || "No proof was kept." : s.done_means ? `Done when: ${s.done_means}` : "The worker decides how to prove it."}</p>
          {wrong !== null ? (
            <form
              className="flex flex-col gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                if (wrong.trim()) props.onReopen(wrong.trim());
              }}
            >
              <input autoFocus aria-label="What's wrong" placeholder="What's wrong with it?" value={wrong} onChange={(e) => setWrong(e.target.value)} className={INPUT} />
              <span className="flex gap-2">
                <button type="submit" disabled={!wrong.trim()} className={PRIMARY}>
                  Reopen it
                </button>
                <button type="button" className={BUTTON} onClick={() => setWrong(null)}>
                  Cancel
                </button>
              </span>
            </form>
          ) : (
            <span className="flex flex-wrap gap-2">
              {s.link && (
                <button type="button" className={BUTTON} onClick={() => openExternal(s.link)}>
                  See it
                </button>
              )}
              {s.state === "done" && (
                <button type="button" className={BUTTON} onClick={() => setWrong("")}>
                  Not right
                </button>
              )}
              {s.state === "skipped" && (
                <button type="button" className={BUTTON} onClick={() => props.onReopen("")}>
                  Do it after all
                </button>
              )}
              {!done && (
                <>
                  <button type="button" className={BUTTON} onClick={() => props.onClose(s, "done")}>
                    Done
                  </button>
                  <button type="button" className={BUTTON} onClick={() => props.onClose(s, "skipped")}>
                    Skip
                  </button>
                  {props.onFirst && (
                    <button type="button" className={BUTTON} onClick={props.onFirst}>
                      Do this next
                    </button>
                  )}
                </>
              )}
            </span>
          )}
        </div>
      )}
    </div>
  );
}

function Bubble(props: { message: Message; title: (id: string | null) => string; last: boolean; onPick: (project: string) => void }): React.JSX.Element {
  const m = props.message;
  const about = props.title(m.project);
  const you = m.who === "you";
  return (
    <div data-testid={`assistant-${m.who}`} className={`flex max-w-[85%] flex-col gap-1 ${you ? "items-end self-end" : "items-start self-start"}`}>
      {about && <span className={`px-1 ${T.small} text-subtle`}>{about}</span>}
      <div className={`${T.base} whitespace-pre-wrap [overflow-wrap:anywhere] ${you ? "rounded-2xl bg-raised px-3.5 py-2" : "px-1"}`}>{m.text}</div>
      {m.details && (
        <details className={`px-1 ${T.small} text-dim`}>
          <summary className="min-h-7 cursor-pointer text-subtle">Details</summary>
          <p className="whitespace-pre-wrap [overflow-wrap:anywhere]">{m.details}</p>
        </details>
      )}
      {/* Once answered, the question belongs to a project. */}
      {props.last && !m.project && m.choices.length > 0 && (
        <span className="flex flex-wrap gap-2 px-1 pt-1">
          {m.choices.map((c) => (
            <button key={c} type="button" className={BUTTON} onClick={() => props.onPick(c)}>
              {props.title(c)}
            </button>
          ))}
        </span>
      )}
    </div>
  );
}

function Composer(props: {
  inputRef: React.RefObject<HTMLTextAreaElement | null>;
  busy: boolean;
  label: string;
  onClear: () => void;
  onSend: (text: string) => Promise<boolean>;
}): React.JSX.Element {
  const [text, setText] = useState("");
  const submit = () => {
    const t = text.trim();
    if (!t || props.busy) return;
    setText("");
    // What they wrote comes back if it couldn't be sent.
    void props.onSend(t).then((ok) => !ok && setText((now) => now || t));
  };
  return (
    <div className="shrink-0 border-t border-line bg-surface px-4 py-3">
      <div className="mx-auto flex w-full max-w-2xl flex-col gap-2">
        {props.label && (
          <span data-testid="assistant-chip" className={`flex max-w-full items-center gap-1.5 self-start rounded-md bg-accent-soft py-0.5 pr-1 pl-2 ${T.small}`}>
            <span className="truncate">{props.label}</span>
            <button type="button" aria-label="Write about anything" onClick={props.onClear} className="grid size-6 place-items-center">
              <X size={13} />
            </button>
          </span>
        )}
        <div className="flex items-end gap-2">
          <textarea
            ref={props.inputRef}
            data-testid="assistant-input"
            aria-label="Tell the assistant"
            placeholder="Tell me what you want done"
            rows={Math.min(6, text.split("\n").length)}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                submit();
              }
            }}
            className={`${INPUT} min-h-11 resize-none`}
          />
          <button type="button" data-testid="assistant-send" aria-label="Send" disabled={!text.trim() || props.busy} onClick={submit} className="grid size-11 shrink-0 place-items-center rounded-lg bg-accent text-accent-fg disabled:opacity-40">
            <ArrowUp size={18} strokeWidth={2.4} />
          </button>
        </div>
      </div>
    </div>
  );
}

function NewProject(props: { onAdd: (title: string, goal: string, limits: string, folder: string) => Promise<void>; onCancel: () => void }): React.JSX.Element {
  const [title, setTitle] = useState("");
  const [goal, setGoal] = useState("");
  const [limits, setLimits] = useState("");
  const [folder, setFolder] = useState("");
  const [folders, setFolders] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    sessions.list().then(
      (l) => {
        const all = [...new Set(l.sessions.filter((s) => !s.gated).map((s) => s.worktree?.repo ?? s.cwd))];
        setFolders(all);
        setFolder((f) => f || (all[0] ?? ""));
      },
      () => {},
    );
  }, []);
  const field = (label: string, el: React.JSX.Element) => (
    <label className={`flex flex-col gap-1 ${T.small} text-dim`}>
      {label}
      {el}
    </label>
  );
  return (
    <form
      data-testid="assistant-new-form"
      className="flex flex-col gap-3 rounded-2xl border border-line bg-surface px-4 py-4"
      onSubmit={(e) => {
        e.preventDefault();
        setBusy(true);
        void props.onAdd(title.trim(), goal.trim(), limits.trim(), folder.trim()).finally(() => setBusy(false));
      }}
    >
      {field("Name", <input autoFocus required maxLength={40} value={title} onChange={(e) => setTitle(e.target.value)} className={INPUT} />)}
      {field("What should be true at the end", <textarea required rows={2} value={goal} onChange={(e) => setGoal(e.target.value)} className={INPUT} />)}
      {field("Limits (optional)", <input placeholder="Don't change the database" value={limits} onChange={(e) => setLimits(e.target.value)} className={INPUT} />)}
      {field(
        "Folder",
        <>
          <input required list="assistant-folders" value={folder} onChange={(e) => setFolder(e.target.value)} className={`${INPUT} font-mono`} />
          <datalist id="assistant-folders">
            {folders.map((f) => (
              <option key={f} value={f} />
            ))}
          </datalist>
        </>,
      )}
      <span className="flex gap-2">
        <button type="submit" disabled={busy} className={PRIMARY}>
          Start
        </button>
        <button type="button" className={BUTTON} onClick={props.onCancel}>
          Cancel
        </button>
      </span>
    </form>
  );
}
