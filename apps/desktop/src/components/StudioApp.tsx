import {
  ArrowUp,
  Bot,
  Check,
  ChevronDown,
  ChevronRight,
  ClipboardCheck,
  Crosshair,
  Gamepad2,
  Globe,
  History,
  Layers,
  LayoutPanelLeft,
  MonitorOff,
  Package,
  Palette,
  Play,
  Plus,
  SlidersHorizontal,
  TriangleAlert,
  Undo2,
  User,
  Users,
  type LucideIcon,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  SECTIONS,
  TEMPLATES,
  WEAPON_FIELDS,
  ask,
  changeLabel,
  clock,
  fieldPath,
  samePath,
  show,
  studio,
  valueAt,
  type Change,
  type FieldDef,
  type Game,
  type GameSummary,
  type SectionDef,
  type Step,
} from "../studio";

// Game Studio, design A ("Preview first", docs/mockups/studio.html in
// game-studio): the game view is the biggest thing on screen, the settings
// form sits beside it and the ask box under it. Fields the agent changed are
// marked until you've seen them. The game is re-read every few seconds, so
// the agent's edits show up as they land.

type Screen = "workspace" | "games" | "assets" | "build" | "playtest" | "changes";

const SCREENS: { id: Screen; label: string; icon: LucideIcon }[] = [
  { id: "games", label: "Games", icon: Gamepad2 },
  { id: "workspace", label: "Workspace", icon: LayoutPanelLeft },
  { id: "assets", label: "Assets", icon: Layers },
  { id: "build", label: "Build", icon: Package },
  { id: "playtest", label: "Playtest", icon: ClipboardCheck },
  { id: "changes", label: "Changes", icon: History },
];

const SECTION_ICON: Record<SectionDef["id"], LucideIcon> = {
  world: Globe,
  player: User,
  weapon: Crosshair,
  enemies: Users,
  look: Palette,
};

const t11 = "text-[length:calc(11px*var(--cs-text,1))]";
const t12 = "text-[length:calc(12px*var(--cs-text,1))]";
const t13 = "text-[length:calc(13px*var(--cs-text,1))]";
const t14 = "text-[length:calc(14px*var(--cs-text,1))]";
const t16 = "text-[length:calc(16px*var(--cs-text,1))]";
const card = "rounded-xl border border-line bg-surface";
const button = `inline-flex items-center gap-1.5 rounded-lg border border-line bg-surface px-2.5 py-1.5 ${t13} font-medium text-fg hover:bg-raised disabled:opacity-50`;
const primary = `inline-flex items-center gap-1.5 rounded-lg bg-ink px-3 py-1.5 ${t13} font-medium text-ink-fg hover:opacity-90 disabled:opacity-50`;
const input = `w-full rounded-lg border border-line bg-canvas px-2.5 py-1.5 ${t13} text-fg outline-none focus:border-accent`;

const GAME_KEY = "cs.studio.game";

export function StudioApp(props: { phone?: boolean; onOpenSession?: (id: string) => void }): React.JSX.Element {
  const [screen, setScreen] = useState<Screen>("workspace");
  const [games, setGames] = useState<GameSummary[] | null>(null);
  const [root, setRoot] = useState("");
  const [gameId, setGameId] = useState<string | null>(() => localStorage.getItem(GAME_KEY));
  const [game, setGame] = useState<Game | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadGames = useCallback(async () => {
    try {
      const r = await studio.games();
      setGames(r.games);
      setRoot(r.root);
      return r.games;
    } catch (e) {
      setError(String(e));
      return [];
    }
  }, []);

  useEffect(() => {
    void loadGames().then((list) => {
      if (list.length === 0) setScreen("games");
      else if (!list.some((g) => g.id === gameId)) setGameId(list[0].id);
    });
    // Only on open: picking a game is the person's from then on.
  }, []);

  const loadGame = useCallback(async () => {
    if (!gameId) return;
    try {
      setGame(await studio.game(gameId));
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  }, [gameId]);

  useEffect(() => {
    if (!gameId) return;
    localStorage.setItem(GAME_KEY, gameId);
    setGame((g) => (g?.id === gameId ? g : null));
    void loadGame();
    const id = setInterval(() => void loadGame(), 4000);
    return () => clearInterval(id);
  }, [gameId, loadGame]);

  /** Runs a change that returns the game as it is now. */
  const act = async (change: () => Promise<Game>): Promise<boolean> => {
    try {
      setGame(await change());
      setError(null);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  };

  const open = (id: string) => {
    setGameId(id);
    setScreen("workspace");
  };

  const created = async (name: string, template: string) => {
    try {
      const g = await studio.create(name, template);
      await loadGames();
      setGame(g);
      open(g.id);
    } catch (e) {
      setError(String(e));
    }
  };

  const ctx: Ctx = { game, act, phone: !!props.phone, onOpenSession: props.onOpenSession, setScreen };
  const body =
    screen === "games" || !game ? (
      screen === "games" || (games && games.length === 0) ? (
        <GamesScreen games={games} root={root} current={gameId} onOpen={open} onCreate={created} phone={!!props.phone} />
      ) : (
        <p className={`p-6 ${t13} text-dim`}>Opening the game…</p>
      )
    ) : screen === "workspace" ? (
      <Workspace {...ctx} game={game} />
    ) : screen === "assets" ? (
      <AssetsScreen {...ctx} game={game} />
    ) : screen === "build" ? (
      <BuildScreen game={game} />
    ) : screen === "playtest" ? (
      <PlaytestScreen game={game} />
    ) : (
      <ChangesScreen {...ctx} game={game} />
    );

  const errorBox = error && (
    <p data-testid="studio-error" className={`mx-4 mt-3 rounded-xl bg-danger-soft px-4 py-2.5 ${t13} text-danger`}>
      {error}
    </p>
  );

  if (props.phone) {
    return (
      <div data-testid="studio" className="flex h-full min-h-0 flex-col">
        <nav className="cs-no-scrollbar flex shrink-0 gap-1.5 overflow-x-auto px-4 pb-2" aria-label="Game Studio">
          {SCREENS.map((s) => (
            <button
              key={s.id}
              data-testid={`studio-nav-${s.id}`}
              onClick={() => setScreen(s.id)}
              aria-current={screen === s.id ? "page" : undefined}
              className={`inline-flex shrink-0 items-center gap-1.5 rounded-full border px-3 py-1.5 ${t13} ${
                screen === s.id ? "border-accent bg-accent-soft font-medium text-fg" : "border-line bg-surface text-dim"
              }`}
            >
              <s.icon size={14} strokeWidth={1.8} />
              {s.label}
            </button>
          ))}
        </nav>
        {errorBox}
        <div className="flex min-h-0 flex-1 flex-col">{body}</div>
      </div>
    );
  }

  return (
    <div data-testid="studio" className="flex h-full min-h-0 bg-canvas text-fg">
      <aside className="flex w-52 shrink-0 flex-col gap-0.5 border-r border-line p-2.5">
        {SCREENS.map((s) => (
          <button
            key={s.id}
            data-testid={`studio-nav-${s.id}`}
            onClick={() => setScreen(s.id)}
            aria-current={screen === s.id ? "page" : undefined}
            className={`flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left ${t13} ${
              screen === s.id ? "bg-accent-soft font-medium text-fg" : "text-dim hover:bg-raised hover:text-fg"
            }`}
          >
            <s.icon size={15} strokeWidth={1.8} />
            <span className="flex-1">{s.label}</span>
            {s.id === "games" && games && <span className={`${t12} text-subtle`}>{games.length}</span>}
            {s.id === "changes" && game && game.changes.length > 0 && <span className={`${t12} text-subtle`}>{game.changes.length}</span>}
          </button>
        ))}
        <p className={`mt-4 mb-1 px-2.5 ${t12} text-subtle`}>Your games</p>
        {games?.map((g) => (
          <button
            key={g.id}
            onClick={() => open(g.id)}
            className={`flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left ${t13} hover:bg-raised ${
              g.id === gameId ? "font-medium text-fg" : "text-dim"
            }`}
          >
            <span className={`size-1.5 rounded-full ${g.id === gameId ? "bg-accent" : "bg-line-strong"}`} />
            <span className="truncate">{g.name}</span>
          </button>
        ))}
        <button data-testid="studio-new" onClick={() => setScreen("games")} className={`${button} mt-2 self-start`}>
          <Plus size={14} /> New game
        </button>
      </aside>
      <main className="flex min-w-0 flex-1 flex-col overflow-hidden">
        {errorBox}
        <div className="flex min-h-0 flex-1 flex-col">{body}</div>
      </main>
    </div>
  );
}

interface Ctx {
  game: Game | null;
  act: (change: () => Promise<Game>) => Promise<boolean>;
  phone: boolean;
  onOpenSession?: (id: string) => void;
  setScreen: (s: Screen) => void;
}

// ---------------------------------------------------------------- workspace

function Workspace(props: Ctx & { game: Game }): React.JSX.Element {
  const { game, phone } = props;
  const [tab, setTab] = useState<"settings" | "changes">("settings");

  if (phone) {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        <div className="cs-no-scrollbar flex-1 overflow-y-auto px-4 pb-4">
          <div className="mb-3 flex items-center justify-between gap-2">
            <h2 className={`${t16} truncate font-semibold`}>{game.name}</h2>
            <CheckChip game={game} />
          </div>
          <LiveView game={game} />
          <div className="my-3 grid grid-cols-2 rounded-lg border border-line bg-surface p-0.5" role="tablist">
            {(["settings", "changes"] as const).map((t) => (
              <button
                key={t}
                role="tab"
                aria-selected={tab === t}
                data-testid={`studio-tab-${t}`}
                onClick={() => setTab(t)}
                className={`rounded-md py-1.5 ${t13} ${tab === t ? "bg-raised font-medium text-fg" : "text-dim"}`}
              >
                {t === "settings" ? "Settings" : `Changes · ${game.changes.length}`}
              </button>
            ))}
          </div>
          {tab === "settings" ? <SettingsForm {...props} /> : <ChangeList {...props} limit={50} />}
        </div>
        <div className="shrink-0 border-t border-line bg-canvas px-4 pt-2.5 pb-3">
          <AskBox {...props} compact />
        </div>
      </div>
    );
  }

  return (
    <div className="flex min-h-0 flex-1">
      <div className="flex min-w-0 flex-1 flex-col gap-3 overflow-y-auto p-4">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className={`${t16} font-semibold`}>{game.name}</h2>
          {game.about && <span className={`rounded-md bg-raised px-1.5 py-0.5 ${t12} text-dim`}>{game.about.split(":")[0]}</span>}
          <span className="flex-1" />
          <CheckChip game={game} />
          <button className={button} disabled title="A playtest plays the game in Unreal Engine, which isn't set up yet">
            <Play size={14} /> Run playtest
          </button>
        </div>
        <LiveView game={game} />
        <div className={`${card} p-3`}>
          <AskBox {...props} />
        </div>
        <div className="grid grid-cols-2 gap-3">
          <div className={`${card} p-3`}>
            <div className="mb-1 flex items-center justify-between">
              <h3 className={`${t13} font-semibold`}>Latest changes</h3>
              {game.changes.length > 3 && (
                <button onClick={() => props.setScreen("changes")} className={`${t12} text-dim hover:text-fg`}>
                  See all {game.changes.length}
                </button>
              )}
            </div>
            <ChangeList {...props} limit={3} />
          </div>
          <div className={`${card} p-3`}>
            <h3 className={`mb-1 ${t13} font-semibold`}>Game file check</h3>
            <CheckReport game={game} />
          </div>
        </div>
      </div>
      <aside className="flex w-[22rem] shrink-0 flex-col border-l border-line">
        <div className="border-b border-line px-4 py-3">
          <div className="flex items-center gap-2">
            <SlidersHorizontal size={15} strokeWidth={1.8} />
            <h3 className={`${t14} flex-1 font-semibold`}>Settings</h3>
            {game.marks.length > 0 && (
              <span data-testid="studio-marks" className={`rounded-md bg-accent-soft px-1.5 py-0.5 ${t12} font-medium text-accent-ink`}>
                {game.marks.length} changed by the agent
              </span>
            )}
          </div>
          <p className={`mt-0.5 ${t12} text-dim`}>Edit here or ask the agent. Both change the same game.</p>
        </div>
        <div className="flex-1 overflow-y-auto">
          <SettingsForm {...props} />
        </div>
        <div className="flex items-center justify-between gap-2 border-t border-line px-4 py-2.5">
          <button
            className={button}
            disabled={game.marks.length === 0}
            onClick={() => void props.act(() => studio.seen(game.id))}
            data-testid="studio-seen"
          >
            <Check size={14} /> Clear the marks
          </button>
          <span className={`truncate ${t12} text-subtle`} title={game.dir}>
            Saves as you go
          </span>
        </div>
      </aside>
    </div>
  );
}

function CheckChip({ game }: { game: Game }): React.JSX.Element {
  const { ok } = game.check;
  const cls = ok ? "bg-raised text-ok" : ok === false ? "bg-danger-soft text-danger" : "bg-warn-soft text-fg";
  return (
    <span data-testid="studio-check" className={`inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 ${t12} font-medium ${cls}`}>
      {ok ? <Check size={12} /> : <TriangleAlert size={12} />}
      {ok ? "Game file OK" : ok === false ? "Game file needs a fix" : "Not checked"}
    </span>
  );
}

function CheckReport({ game }: { game: Game }): React.JSX.Element {
  const lines = game.check.message.split("\n").filter(Boolean);
  if (game.check.ok) {
    return (
      <p className={`${t13} text-dim`}>
        <span className="text-ok">Ready for Unreal to build.</span> {lines[0]?.replace(/^ok: [^·]*· /, "").replace(/ · wrote \.gs\/spec\.json$/, "").replace(/(\d+) boxes/, "$1 blocks").replace(/ · 0 models/, "")}
      </p>
    );
  }
  return (
    <ul className="flex flex-col gap-1.5">
      {lines.slice(0, 6).map((l, i) => (
        <li key={i} className={`flex gap-2 ${t13}`}>
          <TriangleAlert size={14} className="mt-0.5 shrink-0 text-danger" />
          <span>{l}</span>
        </li>
      ))}
      <li className={`${t12} text-subtle`}>{game.check.ok === null ? "" : "The game won't build in Unreal until this is fixed."}</li>
    </ul>
  );
}

/** The game, live from Unreal Editor once it's connected; until then, what's needed. */
function LiveView({ game }: { game: Game }): React.JSX.Element {
  const time = Number(valueAt(game.spec, ["world", "time"]) ?? 15.5);
  return (
    <div
      data-testid="studio-live"
      className="relative flex min-h-56 w-full flex-col items-center justify-center lg:aspect-video gap-2 overflow-hidden rounded-xl border border-line bg-raised px-6 pt-11 pb-6 text-center"
    >
      <span className={`absolute top-2.5 left-2.5 inline-flex items-center gap-1.5 rounded-md bg-surface px-2 py-0.5 ${t12} text-dim`}>
        <span className="size-1.5 rounded-full bg-line-strong" /> No game view yet
      </span>
      <span className={`absolute top-2.5 right-2.5 rounded-md bg-surface px-2 py-0.5 ${t12} text-dim`}>In-game time {clock(time)}</span>
      <MonitorOff size={28} strokeWidth={1.5} className="text-subtle" />
      <p className={`${t14} font-medium`}>You can keep making your game</p>
      <p className={`max-w-md ${t13} text-dim`}>
        Change settings and ask the agent now. To see and play the game here, it needs Unreal Engine 5.9, the free game engine that draws it.
      </p>
      <p className={`max-w-md ${t12} text-subtle`}>
        {game.unreal.project
          ? `Open ${game.unreal.project} in Unreal Editor with the Game Studio plugin on.`
          : "Ask the agent to set up Unreal for this game, or install it from the Epic Games Launcher."}
      </p>
    </div>
  );
}

function AskBox(props: Ctx & { game: Game; compact?: boolean }): React.JSX.Element {
  const [text, setText] = useState("");
  const [state, setState] = useState<{ sending: boolean; session?: string; error?: string }>({ sending: false });
  const box = useRef<HTMLTextAreaElement>(null);
  const suggestions = useMemo(() => {
    const s: string[] = [];
    if (props.game.check.ok === false) s.push("Fix what the check found");
    s.push("Add rain at night", "Shorter rounds", "Add a sniper rifle");
    return s.slice(0, 3);
  }, [props.game.check.ok]);

  const send = async () => {
    const t = text.trim();
    if (!t || state.sending) return;
    setState({ sending: true });
    try {
      const s = await ask(props.game, t);
      setText("");
      setState({ sending: false, session: s.id });
    } catch (e) {
      setState({ sending: false, error: String(e) });
    }
  };

  const field = (
    <textarea
      ref={box}
      data-testid="studio-ask"
      value={text}
      rows={props.compact ? 1 : 2}
      onChange={(e) => setText(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !e.shiftKey) {
          e.preventDefault();
          void send();
        }
      }}
      placeholder="Tell the agent what to change"
      aria-label="Tell the agent what to change"
      className={`${input} resize-none ${props.compact ? "rounded-full px-4 py-2" : ""}`}
    />
  );
  const status = (state.session || state.error) && (
    <p data-testid="studio-ask-status" className={`${t12} ${state.error ? "text-danger" : "text-dim"}`}>
      {state.error ??
        "Sent. Fields the agent changes are marked in Settings."}
      {state.session && props.onOpenSession && (
        <button onClick={() => props.onOpenSession!(state.session!)} className="ml-1.5 font-medium text-fg underline">
          Watch the agent
        </button>
      )}
    </p>
  );

  if (props.compact) {
    return (
      <div className="flex flex-col gap-1.5">
        {status}
        <div className="flex items-end gap-2">
          {field}
          <button
            onClick={() => void send()}
            disabled={!text.trim() || state.sending}
            aria-label="Send"
            data-testid="studio-send"
            className="grid size-9 shrink-0 place-items-center rounded-full bg-ink text-ink-fg disabled:opacity-40"
          >
            <ArrowUp size={16} />
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <Bot size={15} strokeWidth={1.8} className="text-accent-ink" />
        <h3 className={`${t13} flex-1 font-semibold`}>Tell the agent what to change</h3>
        <span className={`${t12} text-subtle`}>Plain words are fine</span>
      </div>
      {field}
      <div className="flex flex-wrap items-center gap-1.5">
        <span className={`${t12} text-subtle`}>Try</span>
        {suggestions.map((s) => (
          <button
            key={s}
            onClick={() => {
              setText(s);
              box.current?.focus();
            }}
            className={`rounded-full border border-line px-2.5 py-1 ${t12} text-dim hover:bg-raised hover:text-fg`}
          >
            {s}
          </button>
        ))}
        <span className="flex-1" />
        <button onClick={() => void send()} disabled={!text.trim() || state.sending} className={primary} data-testid="studio-send">
          {state.sending ? "Starting the agent…" : "Send"} <ArrowUp size={14} />
        </button>
      </div>
      {status}
    </div>
  );
}

// ---------------------------------------------------------------- settings

function SettingsForm(props: Ctx & { game: Game }): React.JSX.Element {
  const [open, setOpen] = useState<SectionDef["id"] | null>("enemies");
  const [weapon, setWeapon] = useState<number | null>(null);
  const { game } = props;
  const weapons = (game.spec.weapon as Record<string, unknown>[] | undefined) ?? [];
  const markedIn = (id: SectionDef["id"]) =>
    game.marks.filter((m) => (id === "look" ? m.path[0] === "look" : m.path[0] === id)).length;

  const summary = (s: SectionDef): string => {
    const v = (k: string) => valueAt(game.spec, fieldPath(s.id, k)) ?? s.fields.find((f) => f.key === k)?.default;
    switch (s.id) {
      case "world":
        return `${show(v("size"))} m · ${clock(Number(v("time")))}`;
      case "player":
        return `${v("health")} health · ${v("speed")} m/s`;
      case "weapon":
        return weapons.length ? weapons.map((w) => w.name).join(", ") : "None";
      case "enemies":
        return `${v("count")} · ${v("speed")} m/s`;
      case "look": {
        const f = s.fields[0];
        return (f.kind === "choice" && f.options.find((o) => o.value === v("look"))?.label) || show(v("look"));
      }
    }
  };

  return (
    <div className={props.phone ? `${card} overflow-hidden` : ""}>
      {SECTIONS.map((s) => {
        const Icon = SECTION_ICON[s.id];
        const isOpen = open === s.id;
        const marked = markedIn(s.id);
        return (
          <section key={s.id} className="border-b border-line last:border-b-0">
            <button
              data-testid={`studio-section-${s.id}`}
              aria-expanded={isOpen}
              onClick={() => setOpen(isOpen ? null : s.id)}
              className="flex w-full items-center gap-2.5 px-4 py-2.5 text-left hover:bg-raised"
            >
              <Icon size={15} strokeWidth={1.8} />
              <span className={`${t13} font-medium`}>{s.label}</span>
              {marked > 0 && (
                <span className={`rounded bg-accent-soft px-1 ${t11} font-medium text-accent-ink`}>{marked} changed by the agent</span>
              )}
              <span className={`min-w-0 flex-1 truncate text-right ${t12} text-dim`}>{summary(s)}</span>
              {isOpen ? <ChevronDown size={14} className="text-subtle" /> : <ChevronRight size={14} className="text-subtle" />}
            </button>
            {isOpen && s.id !== "weapon" && (
              <div className="flex flex-col gap-2.5 px-4 pt-1 pb-3.5">
                {s.fields.map((f) => (
                  <Field key={f.key} {...props} def={f} path={fieldPath(s.id, f.key)} />
                ))}
              </div>
            )}
            {isOpen && s.id === "weapon" && (
              <div className="flex flex-col gap-2 px-4 pt-1 pb-3.5">
                {weapons.length === 0 && <p className={`${t13} text-dim`}>No weapons yet. Ask the agent to add one.</p>}
                {weapons.map((w, i) => {
                  const marks = game.marks.filter((m) => m.path[0] === "weapon" && m.path[1] === i);
                  const isNew = marks.some((m) => m.path.length === 2 && m.was == null);
                  return (
                    <div key={i} className={`rounded-lg border ${isNew ? "border-accent" : "border-line"} bg-canvas`}>
                      <button
                        data-testid={`studio-weapon-${i}`}
                        aria-expanded={weapon === i}
                        onClick={() => setWeapon(weapon === i ? null : i)}
                        className="flex w-full items-center gap-2 px-3 py-2 text-left"
                      >
                        <span className="min-w-0 flex-1">
                          <span className={`flex items-center gap-1.5 ${t13} font-medium`}>
                            {String(w.name ?? `Weapon ${i + 1}`)}
                            {isNew && <span className={`rounded bg-accent-soft px-1 ${t11} text-accent-ink`}>new</span>}
                            {!isNew && marks.length > 0 && <span className="size-1.5 rounded-full bg-accent" />}
                          </span>
                          <span className={`block truncate ${t12} text-dim`}>
                            {show(w.damage ?? 25)} damage · {show(w.rate ?? 8)} shots/s · {show(w.mag ?? 30)} rounds
                            {(w.auto ?? true) ? " · automatic" : ""}
                          </span>
                        </span>
                        {weapon === i ? <ChevronDown size={14} className="text-subtle" /> : <ChevronRight size={14} className="text-subtle" />}
                      </button>
                      {weapon === i && (
                        <div className="flex flex-col gap-2.5 border-t border-line px-3 pt-2.5 pb-3">
                          {WEAPON_FIELDS.map((f) => (
                            <Field key={f.key} {...props} def={f} path={fieldPath("weapon", f.key, i)} />
                          ))}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        );
      })}
    </div>
  );
}

function Field(props: Ctx & { game: Game; def: FieldDef; path: Step[] }): React.JSX.Element {
  const { def, path, game } = props;
  const stored = valueAt(game.spec, path);
  const value = stored ?? def.default;
  const mark = game.marks.find((m) => samePath(m.path, path));
  const save = (v: unknown) => {
    if (JSON.stringify(v) === JSON.stringify(stored)) return;
    void props.act(() => studio.set(game.id, path, v));
  };
  const id = `studio-f-${path.join("-")}`;

  return (
    <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1.15fr)] items-center gap-3">
      <label htmlFor={id} className="min-w-0">
        <span className={`flex flex-wrap items-center gap-1.5 ${t13}`}>
          {def.label}
          {mark && (
            <span data-testid="studio-was" className={`rounded bg-accent-soft px-1 ${t11} font-medium text-accent-ink`}>
              was {show(mark.was)}
            </span>
          )}
        </span>
        {def.hint && <span className={`block ${t11} text-subtle`}>{def.hint}</span>}
      </label>
      <Control id={id} def={def} value={value} onSave={save} />
    </div>
  );
}

function Control(props: { id: string; def: FieldDef; value: unknown; onSave: (v: unknown) => void }): React.JSX.Element {
  const { def, value, onSave, id } = props;
  const [draft, setDraft] = useState<string>(String(value));
  useEffect(() => setDraft(String(value)), [value]);

  if (def.kind === "choice") {
    return (
      <div role="radiogroup" aria-label={def.label} className="flex flex-wrap rounded-lg border border-line bg-canvas p-0.5">
        {def.options.map((o) => (
          <button
            key={String(o.value)}
            role="radio"
            aria-checked={value === o.value}
            onClick={() => onSave(o.value)}
            className={`flex-1 rounded-md px-1.5 py-1 ${t12} ${value === o.value ? "bg-raised font-medium text-fg shadow-card" : "text-dim"}`}
          >
            {o.label}
          </button>
        ))}
      </div>
    );
  }
  if (def.kind === "number") {
    const commit = (s: string) => {
      const n = Number(s);
      if (s.trim() === "" || !Number.isFinite(n)) return setDraft(String(value));
      const clamped = Math.min(def.max ?? Infinity, Math.max(def.min ?? -Infinity, n));
      onSave(clamped);
    };
    const box = (
      <div className="relative min-w-0 flex-1">
        <input
          id={id}
          inputMode="decimal"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={(e) => commit(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
          className={`${input} ${def.unit ? "pr-10" : ""}`}
        />
        {def.unit && <span className={`pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2 ${t12} text-subtle`}>{def.unit}</span>}
      </div>
    );
    if (!def.slider) return box;
    return (
      <div className="flex items-center gap-2">
        <input
          type="range"
          aria-label={def.label}
          min={def.min}
          max={def.max}
          step={def.step ?? 1}
          value={Number(draft) || 0}
          onChange={(e) => setDraft(e.target.value)}
          onPointerUp={(e) => commit((e.target as HTMLInputElement).value)}
          onKeyUp={(e) => commit((e.target as HTMLInputElement).value)}
          className="min-w-0 flex-1 accent-[var(--accent)]"
        />
        <span className="w-[4.5rem] shrink-0">{box}</span>
      </div>
    );
  }
  if (def.kind === "pair") {
    const pair = Array.isArray(value) ? (value as number[]) : [0, 0];
    return (
      <div className="flex items-center gap-1.5">
        {[0, 1].map((i) => (
          <input
            key={`${i}-${pair[i]}`}
            id={i === 0 ? id : undefined}
            aria-label={i === 0 ? `${def.label} width` : `${def.label} depth`}
            inputMode="decimal"
            defaultValue={pair[i]}
            onBlur={(e) => {
              const n = Number(e.target.value);
              if (!Number.isFinite(n) || n <= 0) return void (e.target.value = String(pair[i]));
              const next = [...pair];
              next[i] = n;
              onSave(next);
            }}
            className={input}
          />
        ))}
        <span className={`${t12} text-subtle`}>{def.unit}</span>
      </div>
    );
  }
  if (def.kind === "color") {
    return (
      <div className="flex items-center gap-2">
        <input
          id={id}
          type="color"
          value={String(value)}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={(e) => onSave(e.target.value)}
          className="h-8 w-10 shrink-0 cursor-pointer rounded-md border border-line bg-canvas"
        />
        <span className={`${t12} font-mono text-dim`}>{draft}</span>
      </div>
    );
  }
  return (
    <input
      id={id}
      value={draft}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={(e) => (e.target.value.trim() ? onSave(e.target.value.trim()) : setDraft(String(value)))}
      onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
      className={input}
    />
  );
}

// ---------------------------------------------------------------- changes

function ago(iso: string): string {
  const s = (Date.now() - Date.parse(iso)) / 1000;
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  const d = new Date(iso);
  if (s < 86400) return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return d.toLocaleDateString([], { month: "short", day: "numeric" });
}

/** A plain value can be put back; a whole added weapon or box can't from here. */
const undoable = (c: Change): boolean => c.from != null && (typeof c.from !== "object" || Array.isArray(c.from));

function ChangeList(props: Ctx & { game: Game; limit: number }): React.JSX.Element {
  const { game } = props;
  if (game.changes.length === 0) {
    return <p className={`py-1 ${t13} text-dim`}>Nothing changed yet. Edit a setting or ask the agent.</p>;
  }
  return (
    <ul data-testid="studio-changes" className="divide-y divide-line">
      {game.changes.slice(0, props.limit).map((c, i) => (
        <li key={`${c.at}-${i}`} className="flex items-center gap-2 py-2">
          <span className="min-w-0 flex-1">
            <span className={`block ${t13}`}>
              {changeLabel(c.path)}{" "}
              <b className="font-semibold whitespace-nowrap">
                {c.from == null ? `added` : `${show(c.from)} → ${show(c.to)}`}
              </b>
            </span>
            <span className={`block ${t12} text-subtle`}>
              {c.by === "agent" ? "The agent" : "You"} · {ago(c.at)}
            </span>
          </span>
          {undoable(c) && (
            <button
              aria-label={`Undo: ${changeLabel(c.path)}`}
              title="Put the old value back"
              onClick={() => void props.act(() => studio.set(game.id, c.path, c.from))}
              className="inline-flex shrink-0 items-center gap-1 rounded-md px-1.5 py-1 text-dim hover:bg-raised hover:text-fg"
            >
              <Undo2 size={14} />
              <span className={t12}>Undo</span>
            </button>
          )}
        </li>
      ))}
    </ul>
  );
}

function ChangesScreen(props: Ctx & { game: Game }): React.JSX.Element {
  const agent = props.game.changes.filter((c) => c.by === "agent").length;
  return (
    <Page title="What changed" subtitle={`${props.game.name} · ${props.game.changes.length} changes, ${agent} by the agent`} phone={props.phone}>
      <div className={`${card} px-4`}>
        <ChangeList {...props} limit={50} />
      </div>
      <p className={`${t12} text-subtle`}>Undo puts the old value back in game.toml. The agent sees it the next time it reads the file.</p>
    </Page>
  );
}

// ---------------------------------------------------------------- other screens

function Page(props: { title: string; subtitle?: string; phone: boolean; action?: React.ReactNode; children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="flex-1 overflow-y-auto">
      <div className={`mx-auto flex w-full max-w-3xl flex-col gap-4 ${props.phone ? "px-4 pb-10" : "px-6 py-5"}`}>
        <div className="flex items-start gap-3">
          <div className="min-w-0 flex-1">
            <h2 className={`${t16} font-semibold`}>{props.title}</h2>
            {props.subtitle && <p className={`${t13} text-dim`}>{props.subtitle}</p>}
          </div>
          {props.action}
        </div>
        {props.children}
      </div>
    </div>
  );
}

function GamesScreen(props: {
  games: GameSummary[] | null;
  root: string;
  current: string | null;
  phone: boolean;
  onOpen: (id: string) => void;
  onCreate: (name: string, template: string) => Promise<void>;
}): React.JSX.Element {
  const [name, setName] = useState("");
  const [template, setTemplate] = useState<string>("shooter");
  const [busy, setBusy] = useState(false);
  const start = async () => {
    if (!name.trim()) return;
    setBusy(true);
    await props.onCreate(name.trim(), template);
    setBusy(false);
  };
  return (
    <Page title="Your games" subtitle={props.root ? `Kept in ${props.root.replace(/^\/Users\/[^/]+/, "~")}` : undefined} phone={props.phone}>
      {props.games && props.games.length === 0 && (
        <p className={`${card} px-4 py-3 ${t13} text-dim`}>No games yet. Start one below: it takes a few seconds.</p>
      )}
      {props.games && props.games.length > 0 && (
        <div className={`grid gap-2.5 ${props.phone ? "grid-cols-1" : "grid-cols-3"}`}>
          {props.games.map((g) => (
            <button
              key={g.id}
              data-testid={`studio-game-${g.id}`}
              onClick={() => props.onOpen(g.id)}
              className={`${card} flex flex-col gap-1 p-3 text-left hover:border-line-strong ${g.id === props.current ? "border-accent" : ""}`}
            >
              <span className={`${t14} font-semibold`}>{g.name}</span>
              <span className={`${t12} text-dim`}>{g.about.split(":")[0] || "Game"}</span>
              <span className={`${t12} text-subtle`}>Changed {ago(new Date(g.changed * 1000).toISOString())}</span>
            </button>
          ))}
        </div>
      )}
      <h3 className={`mt-2 ${t14} font-semibold`}>Start a new game from</h3>
      <div role="radiogroup" aria-label="Starting point" className={`${card} divide-y divide-line`}>
        {TEMPLATES.map((t) => (
          <button
            key={t.id}
            role="radio"
            aria-checked={template === t.id}
            onClick={() => setTemplate(t.id)}
            className="flex w-full items-center gap-3 px-4 py-2.5 text-left hover:bg-raised"
          >
            <span className={`grid size-4 shrink-0 place-items-center rounded-full border ${template === t.id ? "border-accent" : "border-line-strong"}`}>
              {template === t.id && <span className="size-2 rounded-full bg-accent" />}
            </span>
            <span className="min-w-0 flex-1">
              <span className={`block ${t13} font-medium`}>{t.label}</span>
              <span className={`block ${t12} text-dim`}>{t.about}</span>
            </span>
          </button>
        ))}
      </div>
      <div className="flex items-center gap-2">
        <input
          data-testid="studio-new-name"
          value={name}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && void start()}
          placeholder="Name, like Steel Yard"
          aria-label="New game's name"
          className={input}
        />
        <button data-testid="studio-start" onClick={() => void start()} disabled={!name.trim() || busy} className={primary}>
          {busy ? "Starting…" : "Start"}
        </button>
      </div>
    </Page>
  );
}

const SOURCES = [
  { name: "Poly Haven", what: "Models, textures, skies", licence: "CC0" },
  { name: "ambientCG", what: "Textures", licence: "CC0" },
  { name: "Kenney", what: "Models, sounds", licence: "CC0" },
  { name: "Quaternius", what: "Models, characters", licence: "CC0" },
];

function AssetsScreen(props: Ctx & { game: Game }): React.JSX.Element {
  return (
    <Page title="Assets" subtitle={`Adding to ${props.game.name}`} phone={props.phone}>
      <div className={`${card} p-3`}>
        <AskBox {...props} />
        <p className={`mt-2 ${t12} text-subtle`}>
          Say what you need, like "find a rusty crate and an evening sky, free only". The agent searches with `gs asset`, adds the files to the game and
          credits them in assets/CREDITS.md.
        </p>
      </div>
      <h3 className={`${t14} font-semibold`}>Where assets come from</h3>
      <ul className={`${card} divide-y divide-line`}>
        {SOURCES.map((s) => (
          <li key={s.name} className="flex items-center gap-3 px-4 py-2.5">
            <span className="min-w-0 flex-1">
              <span className={`block ${t13} font-medium`}>{s.name}</span>
              <span className={`block ${t12} text-dim`}>{s.what}</span>
            </span>
            <span className={`rounded bg-raised px-1.5 py-0.5 ${t12} font-medium text-ok`}>{s.licence}</span>
            <span className={`${t12} text-dim`}>Free</span>
          </li>
        ))}
        <li className={`px-4 py-2.5 ${t12} text-subtle`}>Paid stores (Fab paid listings, TurboSquid) aren't connected yet.</li>
      </ul>
    </Page>
  );
}

const TARGETS = ["Mac", "Windows", "Linux", "Android", "iPhone"];

function BuildScreen({ game }: { game: Game }): React.JSX.Element {
  const look = String(valueAt(game.spec, ["look"]) ?? "auto");
  return (
    <Page title="Build" subtitle={`${game.name} · Unreal Engine 5.9`} phone={false} action={<button className={primary} disabled>Build all</button>}>
      <ul className={`${card} divide-y divide-line`}>
        {TARGETS.map((t) => (
          <li key={t} className="flex items-center gap-3 px-4 py-2.5">
            <span className={`flex-1 ${t13} font-medium`}>{t}</span>
            <span className={`rounded bg-raised px-1.5 py-0.5 ${t12} text-dim`}>Needs Unreal Editor</span>
          </li>
        ))}
      </ul>
      <p className={`${t13} text-dim`}>
        Builds run in Unreal. Once the editor is connected, each platform builds here and you can download it. Graphics: <b className="text-fg">{look}</b>{" "}
        (change it under Settings → Look).
      </p>
    </Page>
  );
}

function PlaytestScreen({ game }: { game: Game }): React.JSX.Element {
  return (
    <Page title="Playtest" subtitle={game.name} phone={false}>
      <div className={`${card} flex flex-col items-center gap-2 px-6 py-10 text-center`}>
        <ClipboardCheck size={26} strokeWidth={1.5} className="text-subtle" />
        <p className={`${t14} font-medium`}>No playtests yet</p>
        <p className={`max-w-md ${t13} text-dim`}>
          A playtest plays the game in Unreal on each device and checks it the way a player sees it: whether enemies are easy to spot, text is big enough,
          the frame rate holds and nothing flashes too much. Each finding links to the moment in the video.
        </p>
        <p className={`${t12} text-subtle`}>Needs Unreal Editor connected.</p>
      </div>
    </Page>
  );
}
