import { CircleAlert, CircleCheck, CircleMinus, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { openUrl, setup, setupAvailable, type SetupStatus } from "../setup";
import { computer } from "../format";
import { Card, Row } from "./SettingsPanel";

type Level = "ok" | "missing" | "optional";

const LEVELS: Record<Level, { icon: typeof CircleCheck; className: string }> = {
  ok: { icon: CircleCheck, className: "text-ok" },
  missing: { icon: CircleAlert, className: "text-danger" },
  optional: { icon: CircleMinus, className: "text-dim" },
};

const buttonClass =
  "rounded-lg border border-line px-3 py-1 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-fg hover:bg-raised disabled:opacity-40";

function Badge(props: { id: string; level: Level; label: string }): React.JSX.Element {
  const { icon: Icon, className } = LEVELS[props.level];
  return (
    <span data-testid={`setup-${props.id}-status`} className={`flex items-center gap-1 text-[length:calc(12.5px*var(--cs-text,1))] ${className}`}>
      <Icon size={14} strokeWidth={1.9} />
      {props.label}
    </span>
  );
}

/** What Commonshell needs on this computer, and buttons to get what's missing. */
export function SetupCard(props: { claudePath: string | null }): React.JSX.Element | null {
  return setupAvailable ? <Setup claudePath={props.claudePath} /> : null;
}

function Setup(props: { claudePath: string | null }): React.JSX.Element {
  const [status, setStatus] = useState<SetupStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState<"claude" | "cs" | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setStatus(await setup.status(props.claudePath));
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [props.claudePath]);

  useEffect(() => {
    void reload();
  }, [reload]);

  const act = async (which: "claude" | "cs", run: () => Promise<string>) => {
    setBusy(which);
    setMessage(null);
    setError(null);
    try {
      setMessage(await run());
      await reload();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const installClaude = () =>
    act("claude", async () => `Claude Code installed. Open a new session to sign in.\n${await setup.installClaude()}`);

  const linkPf = () =>
    act("cs", async () => {
      const r = await setup.linkPf();
      if (r.added) return `Added ${r.link} to your PATH. Open a new terminal to use cs.`;
      return r.dir_on_path ? `Linked ${r.link}` : `Linked ${r.link}. Add ~/.local/bin to your PATH to use it in a terminal.`;
    });

  const footer = (
    <div className="flex items-center justify-end gap-3 px-4 py-3">
      {error ? (
        <p data-testid="setup-error" className="mr-auto text-[length:calc(12.5px*var(--cs-text,1))] whitespace-pre-wrap text-danger">
          {error}
        </p>
      ) : (
        message && (
          <p data-testid="setup-message" className="mr-auto text-[length:calc(12.5px*var(--cs-text,1))] whitespace-pre-wrap text-dim">
            {message}
          </p>
        )
      )}
      <button
        type="button"
        data-testid="setup-refresh"
        aria-label="Check again"
        disabled={loading || busy !== null}
        onClick={() => void reload()}
        className="grid size-8 place-items-center rounded-lg text-dim hover:bg-raised hover:text-fg disabled:opacity-40"
      >
        <RefreshCw size={14} strokeWidth={1.8} className={loading ? "animate-spin" : ""} />
      </button>
    </div>
  );

  if (!status) {
    return (
      <Card title="Setup">
        <Row label={`Checking this ${computer}…`}>
          <span />
        </Row>
        {footer}
      </Card>
    );
  }

  const { macos, claude, kiro, chrome, docker, memory_graph: graph, cs } = status;
  const memory: [Level, string] = graph.up
    ? ["ok", "Running"]
    : graph.off
      ? ["optional", "Turned off"]
      : docker.found && docker.running
      ? ["optional", "Starting…"]
      : docker.found
        ? ["optional", "Docker isn't running"]
        : ["optional", "Local only"];

  return (
    <Card title="Setup">
      {macos.name === "Windows" ? (
        <Row label="Windows" hint="Commonshell needs Windows 10 (version 1809) or later, 64-bit.">
          <div className="flex items-center gap-2">
            <Badge id="macos" level={macos.supported ? "ok" : "missing"} label={macos.supported ? macos.version : `${macos.version}: please update`} />
          </div>
        </Row>
      ) : macos.name === "Linux" ? (
        <Row label="Linux" hint="Commonshell runs on Linux with WebKitGTK 4.1 (Ubuntu 22.04 or later).">
          <div className="flex items-center gap-2">
            <Badge id="macos" level="ok" label={macos.version} />
          </div>
        </Row>
      ) : (
        <Row label="macOS" hint={`Commonshell and Claude Code need macOS ${macos.minimum} or later.`}>
          <div className="flex items-center gap-2">
            <Badge
              id="macos"
              level={macos.supported ? "ok" : "missing"}
              label={macos.supported ? `macOS ${macos.version}` : `macOS ${macos.version}: please update`}
            />
          </div>
        </Row>
      )}

      <Row
        label="Claude Code"
        hint={
          claude.found
            ? claude.path
            : "Commonshell runs Claude Code. Install it with Anthropic's installer, then sign in with your own Claude account in a new session."
        }
      >
        <div className="flex items-center gap-2">
          <Badge
            id="claude"
            level={claude.found ? "ok" : "missing"}
            label={claude.found ? claude.version || "Installed" : "Not installed"}
          />
          {!claude.found && (
            <button
              type="button"
              data-testid="setup-claude-install"
              disabled={busy !== null}
              onClick={() => void installClaude()}
              className={buttonClass}
            >
              {busy === "claude" ? "Installing…" : "Install Claude Code"}
            </button>
          )}
        </div>
      </Row>

      <Row
        label="Kiro CLI"
        hint={
          !kiro?.found
            ? "Optional: tabs can run Kiro instead of Claude Code. Install it from kiro.dev."
            : kiro.signed_in
              ? kiro.path
              : "Sign in once in a terminal: kiro-cli login"
        }
      >
        <Badge
          id="kiro"
          level={kiro?.found ? (kiro.signed_in ? "ok" : "missing") : "optional"}
          label={!kiro?.found ? "Not installed" : kiro.signed_in ? kiro.version || "Installed" : "Not signed in"}
        />
      </Row>

      <Row label="Google Chrome" hint="For web tests.">
        <div className="flex items-center gap-2">
          <Badge id="chrome" level={chrome.found ? "ok" : "optional"} label={chrome.found ? "Installed" : "Not installed"} />
          {!chrome.found && (
            <button
              type="button"
              data-testid="setup-chrome-get"
              disabled={busy !== null}
              onClick={() => void openUrl("https://www.google.com/chrome/")}
              className={buttonClass}
            >
              Get Chrome
            </button>
          )}
        </div>
      </Row>

      <Row
        label="Learning memory"
        hint="Remembers what worked across sessions. The memory graph runs in Docker; without it, learnings are kept locally."
      >
        <div className="flex items-center gap-2">
          <Badge id="memory" level={memory[0]} label={memory[1]} />
          {!docker.found && !graph.off && (
            <button
              type="button"
              data-testid="setup-docker-get"
              disabled={busy !== null}
              onClick={() => void openUrl(`https://docs.docker.com/desktop/setup/install/${computer === "Mac" ? "mac" : "windows"}-install/`)}
              className={buttonClass}
            >
              Get Docker
            </button>
          )}
        </div>
      </Row>

      {cs.bundled && (
        <Row label="cs command" hint="Use Commonshell from a terminal.">
          <div className="flex items-center gap-2">
            <Badge id="cs" level={cs.on_path ? "ok" : "optional"} label={cs.on_path ? "On your PATH" : "Not linked"} />
            {!cs.on_path && (
              <button
                type="button"
                data-testid="setup-cs-link"
                disabled={busy !== null}
                onClick={() => void linkPf()}
                className={buttonClass}
              >
                {busy === "cs" ? "Adding…" : "Add to PATH"}
              </button>
            )}
          </div>
        </Row>
      )}

      {footer}
    </Card>
  );
}
