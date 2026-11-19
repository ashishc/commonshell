import { ShieldCheck, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { timeAgo } from "../format";
import { sessions, type GradeStats, type GradingMode, type PermissionsInfo } from "../sessions";
import { Card, Row } from "./SettingsPanel";

const MODES: { value: GradingMode; label: string; hint: string; disabled?: string; danger?: boolean }[] = [
  {
    value: "shadow",
    label: "Shadow",
    hint: "Commonshell grades every request and keeps score, but you're asked as before.",
  },
  { value: "careful", label: "Careful", hint: "Only reads inside the project go ahead without asking." },
  {
    value: "balanced",
    label: "Balanced",
    hint: "Reads and project edits go ahead; local commands once you've approved them 3 times. Pushes, deploys and anything destructive always ask.",
  },
  {
    value: "autonomous",
    label: "Autonomous",
    hint: "Also network installs you've approved 5 times. Other coding agents run in a sandbox (macOS, or Linux with bubblewrap) that only lets them write inside the project; Claude tabs stay Balanced.",
  },
  {
    value: "yolo",
    label: "YOLO",
    danger: true,
    hint: "Never asks. Every agent runs every command and edit without approval, including deletes, pushes and anything outside the project, with no sandbox. Claude asks you once to accept its own Bypass Permissions warning. Use it only in a project you can afford to lose.",
  },
];

const GRADES: { id: string; label: string }[] = [
  { id: "G0", label: "G0 · reads" },
  { id: "G1", label: "G1 · project edits" },
  { id: "G2", label: "G2 · local commands" },
  { id: "G3", label: "G3 · network, unknown" },
  { id: "G4", label: "G4 · beyond the project" },
  { id: "G5", label: "G5 · destructive" },
];

/** Answers needed before a grade's automatic approval is trusted (spec §4.4). */
const NEEDED = 500;

function readiness(id: string, s: GradeStats | undefined): string {
  if (id === "G4" || id === "G5") return "Always asks";
  if (!s || s.answered === 0) return "No answers yet";
  const bar = id === "G3" ? 0 : Math.floor(s.answered / 100);
  if (s.false_allows > bar) return `${s.false_allows} wrong guesses: keep asking`;
  if (s.answered < NEEDED) return `${s.answered} of ${NEEDED} answers`;
  return "Ready";
}

export function PermissionsPanel(props: {
  mode: GradingMode;
  onMode: (mode: GradingMode) => void;
}): React.JSX.Element {
  const [info, setInfo] = useState<PermissionsInfo | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setInfo(await sessions.permissions());
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const revoke = async (cwd: string, signature: string) => {
    try {
      await sessions.revokeTrust(cwd, signature);
      await load();
    } catch (e) {
      setError(String(e));
    }
  };

  const projects = Object.entries(info?.projects ?? {}).filter(([, sigs]) => Object.keys(sigs).length > 0);

  return (
    <div data-testid="permissions" className="flex flex-col gap-7">
      <Card title="Permission grading">
        <p className="px-4 py-3 text-[length:calc(12.5px*var(--pf-text,1))] text-dim">
          Every action an agent asks to take is graded, from G0 (reads) to G5 (destructive). Safe ones can go ahead
          without asking, based on fixed rules and what you've approved before. Changes to agent settings, keys and
          memory are always refused.
        </p>
        <div role="radiogroup" aria-label="Grading mode" className="flex flex-col gap-1 px-3 pb-3">
          {MODES.map((m) => (
            <label
              key={m.value}
              className={`flex gap-3 rounded-lg border p-3 ${
                props.mode === m.value ? (m.danger ? "border-danger bg-danger-soft" : "border-accent bg-accent-soft") : "border-line"
              } ${m.disabled ? "opacity-50" : "hover:bg-raised"}`}
            >
              <input
                type="radio"
                name="grading"
                value={m.value}
                data-testid={`grading-${m.value}`}
                checked={props.mode === m.value}
                disabled={!!m.disabled}
                onChange={() => props.onMode(m.value)}
                className="mt-0.5"
              />
              <span className="min-w-0">
                <span className={`block text-[length:calc(13px*var(--pf-text,1))] font-medium ${m.danger ? "text-danger" : "text-fg"}`}>{m.label}</span>
                <span className="mt-0.5 block text-[length:calc(12px*var(--pf-text,1))] text-dim">{m.disabled ?? m.hint}</span>
              </span>
            </label>
          ))}
        </div>
      </Card>

      <Card title="Track record">
        <p className="px-4 py-3 text-[length:calc(12.5px*var(--pf-text,1))] text-dim">
          How often Commonshell's call matched yours. A grade is ready for Balanced after {NEEDED} answers with almost
          no wrong guesses (none for G3).
        </p>
        {GRADES.map((g) => {
          const s = info?.stats[g.id];
          return (
            <Row key={g.id} label={g.label} hint={readiness(g.id, s)}>
              <span data-testid={`grade-${g.id}`} className="text-[length:calc(12px*var(--pf-text,1))] text-dim tabular-nums">
                {s ? `${s.would_save} would skip · ${s.false_allows} wrong · ${s.auto_allowed} auto` : "—"}
              </span>
            </Row>
          );
        })}
      </Card>

      <Card title="Learned">
        {projects.length === 0 && (
          <p className="px-4 py-3 text-[length:calc(12.5px*var(--pf-text,1))] text-dim">
            Nothing yet. Approvals you give are remembered per project.
          </p>
        )}
        {projects.map(([cwd, sigs]) =>
          Object.entries(sigs).map(([sig, r]) => (
            <div key={`${cwd}:${sig}`} data-testid="trust-row" className="flex items-center gap-3 px-4 py-2.5">
              <ShieldCheck size={14} className={r.denials > 0 ? "text-danger" : "text-ok"} />
              <div className="min-w-0 flex-1">
                <p className="truncate font-mono text-[length:calc(12.5px*var(--pf-text,1))] text-fg">{sig}</p>
                <p className="truncate text-[length:calc(11.5px*var(--pf-text,1))] text-dim">
                  {cwd} · approved {r.approvals}×{r.denials > 0 ? ` · denied ${r.denials}×` : ""}
                  {r.last_approved_at ? ` · ${timeAgo(Date.parse(r.last_approved_at) / 1000)}` : ""}
                </p>
              </div>
              <button
                type="button"
                aria-label={`Forget ${sig}`}
                onClick={() => void revoke(cwd, sig)}
                className="grid size-7 shrink-0 place-items-center rounded-md text-dim hover:bg-raised hover:text-danger"
              >
                <Trash2 size={14} />
              </button>
            </div>
          )),
        )}
      </Card>

      <Card title="Recent decisions">
        {(info?.recent ?? []).length === 0 && <p className="px-4 py-3 text-[length:calc(12.5px*var(--pf-text,1))] text-dim">None yet.</p>}
        {info?.recent.slice(0, 20).map((e, i) => (
          <div key={i} data-testid="decision-row" className="flex items-center gap-3 px-4 py-2">
            <span className="w-7 shrink-0 font-mono text-[length:calc(11.5px*var(--pf-text,1))] text-subtle">{e.grade}</span>
            <span className="min-w-0 flex-1 truncate text-[length:calc(12.5px*var(--pf-text,1))] text-fg" title={e.reason}>
              {e.signature === "denied" ? e.reason : e.signature}
            </span>
            <span className="shrink-0 text-[length:calc(11.5px*var(--pf-text,1))] text-dim">
              {e.auto ? `${e.auto === "allow" ? "allowed" : "denied"} automatically` : e.answer ? `you: ${e.answer}` : ""}
            </span>
          </div>
        ))}
        {error && <p className="px-4 py-2 text-[length:calc(12.5px*var(--pf-text,1))] text-danger">{error}</p>}
      </Card>
    </div>
  );
}
