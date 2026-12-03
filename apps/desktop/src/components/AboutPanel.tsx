import { ArrowUpRight } from "lucide-react";
import { useEffect, useState } from "react";
import { Logo } from "./Logo";
import { openExternal } from "./Markdown";
import { Card } from "./SettingsPanel";
import { UpdateCard } from "./UpdateControl";

// The About page: what Commonshell is, who makes it, and exactly what it
// counts about how it is used. COUNTED must match the events in
// crates/cs-core/src/telemetry.rs and pwa/track.ts: add a line here when you add
// an event there.

const MAKER_URL = "https://openaloud.com";

const COUNTED: { event: string; what: string }[] = [
  { event: "app_opened", what: "Commonshell was opened." },
  { event: "learning_recorded", what: "A learning was saved, and its kind (worked, failed, decision, environment, note or procedure)." },
  { event: "recall_served", what: "How many learnings were given to an agent, as a range (none, 1–5, 6–20, 21 or more)." },
  { event: "research_reused", what: "A stored research answer was used in place of a web search." },
  { event: "microbrowser_run", what: "A browser test finished, and whether it passed." },
  { event: "panel_viewed", what: "Settings, Memory or Team was opened." },
  { event: "session_started", what: "A coding-agent session was started." },
  { event: "turn_finished", what: "An agent finished a turn (done), or its session closed in the middle of one (exited)." },
  { event: "learning_flagged", what: "A learning was marked wrong after an agent checked it." },
  { event: "team_created", what: "A team was created on this computer." },
  { event: "team_joined", what: "This computer joined a team with an invite." },
];

const PHONE: string[] = [
  "That the phone app was opened, and whether it was from the home screen.",
  "Showing the install prompt, and accepting it.",
  "Pairing with a computer: attempted, succeeded or failed.",
  "Which phone tab was opened, and that a message was sent (never its text).",
  "Each count carries a random ID kept on that phone, separate from the computer's. It is made only when you turn counts on, and deleted when you turn them off.",
];

const NEVER: string[] = [
  "What you type or ask: prompts, replies, and the text of learnings.",
  "Code, file contents, and the names of files, folders, projects, sessions or teams.",
  "Paths, web addresses you visit, keys and tokens.",
  "Who you are: your name, email, accounts, teams, or anything about your computer. The install ID is random and made from none of these.",
];

const body = "text-[length:calc(13.5px*var(--cs-text,1))] leading-relaxed";

export function AboutPanel(props: { /** On a paired phone: no Mac app updater. */ phone?: boolean }): React.JSX.Element {
  const [version, setVersion] = useState<string | null>(null);

  useEffect(() => {
    import("@tauri-apps/api/app")
      .then(({ getVersion }) => getVersion())
      .then(setVersion)
      .catch(() => setVersion(null));
  }, []);

  return (
    <div data-testid="about" className="flex flex-col gap-6">
      <header className="flex items-center gap-4 rounded-xl border border-line bg-surface px-5 py-5">
        <Logo size={56} />
        <div className="flex min-w-0 flex-col gap-1">
          <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
            <h2 className="text-[length:calc(20px*var(--cs-text,1))] font-semibold tracking-tight text-fg">Commonshell</h2>
            {version && (
              <span
                data-testid="about-version"
                className="rounded-full bg-raised px-2 py-0.5 font-mono text-[length:calc(11.5px*var(--cs-text,1))] text-dim"
              >
                {version}
              </span>
            )}
          </div>
          <p data-testid="about-value" className={`${body} font-medium text-fg`}>
            A coding agent that remembers what worked on your project, and spends fewer tokens doing it.
          </p>
          <p className={`${body} text-dim`}>
            It runs Claude Code and Kiro in tabs on your computer, records what worked, what failed and why on each project,
            and gives that back to the next session. Every tab starts with settings that cut tokens. What it learns is kept
            on your computer.
          </p>
        </div>
      </header>

      <Card title="Made by">
        <div data-testid="about-maker" className="flex flex-col gap-3 px-4 py-4">
          <p className={`${body} text-fg`}>
            Commonshell is made by the maker of OpenAloud, a free app that reads your books aloud on Mac and Windows,
            with everything running on your own machine.
          </p>
          <button
            type="button"
            data-testid="about-maker-link"
            onClick={() => openExternal(MAKER_URL)}
            className="flex items-center gap-1.5 self-start rounded-lg border border-line px-3 py-1.5 text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg hover:bg-raised"
          >
            More about the maker at openaloud.com
            <ArrowUpRight size={14} strokeWidth={2} className="text-subtle" />
          </button>
        </div>
      </Card>

      {props.phone ? (
        <Card title="Software update">
          <p data-testid="update-phone" className={`px-4 py-3.5 ${body} text-dim`}>
            This phone app updates itself. Update Commonshell on your Mac from its own Settings → About.
          </p>
        </Card>
      ) : (
        <UpdateCard version={version} />
      )}

      <Card title="What we count">
        <div className="flex flex-col gap-4 px-4 py-4">
          <p className={`${body} text-dim`}>Nothing is counted unless you turn on usage counts. This is everything they include, so you can decide.</p>
          <ul data-testid="about-counted" className="flex flex-col gap-2.5">
            {COUNTED.map(({ event, what }) => (
              <li key={event} className={`flex gap-3 ${body} text-fg`}>
                <code className="shrink-0 self-start rounded bg-raised px-1.5 py-0.5 font-mono text-[length:calc(12px*var(--cs-text,1))] text-dim">
                  {event}
                </code>
                <span className="min-w-0">{what}</span>
              </li>
            ))}
          </ul>
          <p data-testid="about-carries" className={`text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed text-dim`}>
            Every count carries the app version, your platform and a random install ID. Counts are grouped into ranges and sent every five minutes.
          </p>
        </div>
      </Card>

      <Card title="The phone web app">
        <ul className={`flex list-disc flex-col gap-1.5 py-4 pr-4 pl-9 ${body} text-fg`}>
          {PHONE.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      </Card>

      <Card title="What we never count">
        <ul data-testid="about-never" className={`flex list-disc flex-col gap-1.5 py-4 pr-4 pl-9 ${body} text-fg`}>
          {NEVER.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      </Card>

      <Card title="Where it goes">
        <div className={`flex flex-col gap-3 px-4 py-4 ${body} text-dim`}>
          <p>
            While they are on, counts are sent to Analite, our analytics service at app.analite.dev. Analite uses no cookies. The random
            install ID lets us count how many installs there are and how long they keep using Commonshell; it can&apos;t
            be traced back to you.
          </p>
          <p>
            Usage counts are off until you turn them on: in Settings → General → Privacy on this computer, and in Settings
            on each phone. Turning them off deletes the ID and anything not yet sent.
          </p>
        </div>
      </Card>
    </div>
  );
}
