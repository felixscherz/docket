import { useState } from "react";
import type { Goal, Project, Session } from "./api";
import { activityLabel, harnessLabel, readOnly, statusLabel } from "./api";
import { SessionDetail } from "./SessionDetail";
import { StartSession } from "./StartSession";
import { DoneDialog } from "./DoneDialog";
import { changesLong } from "./GoalList";

const rank: Record<string, number> = {
  waiting: 0,
  interrupted: 1,
  error: 1,
  unread: 2,
  working: 3,
};

export function sortSessions(s: Session[]) {
  return [...s].sort(
    (a, b) =>
      (rank[a.activity] ?? 4) - (rank[b.activity] ?? 4) ||
      Number(a.place === "ended") - Number(b.place === "ended"),
  );
}

export function GoalPanel({
  project,
  goal,
  session,
  onSelectSession,
  onChanged,
  onClosedGoal,
}: {
  project: Project;
  goal: Goal;
  session: string | null;
  onSelectSession: (id: string) => void;
  onChanged: () => void;
  onClosedGoal: () => void;
}) {
  const [showClosed, setShowClosed] = useState(false);
  const [starting, setStarting] = useState(false);
  const [closing, setClosing] = useState(false);
  const sessions = sortSessions(goal.sessions);
  const open = sessions.filter((s) => !s.closed);
  const closed = sessions.filter((s) => s.closed);
  const shown = showClosed ? sessions : open;
  const selected =
    sessions.find((s) => s.id === session) ?? (session ? undefined : open[0] ?? undefined);

  return (
    <div className="goal-panel">
      <header className="goal-head">
        <div className="goal-head-main">
          <div className="goal-head-title">
            <h1>{goal.slug}</h1>
            <span className={`pill status-${goal.status}`}>{statusLabel[goal.status] ?? goal.status}</span>
          </div>
          {goal.title && goal.title !== goal.slug && <p className="goal-subtitle">{goal.title}</p>}
          <div className="repos">
            {goal.repos.length === 0 && (
              <span className="muted small">No repositories: agents will not have a worktree in this goal.</span>
            )}
            {goal.repos.map((r) => (
              <span key={r.repo} className="repo">
                <span className="mono">{r.repo}</span>
                <span className="muted mono">{r.branch ?? "no branch"}</span>
                <span className="muted mono" title="since the base branch, committed and uncommitted">
                  {changesLong(r.changes)}
                </span>
                {r.pr ? (
                  <a href={r.pr.url} target="_blank" rel="noreferrer" className={`pr pr-${r.pr.state}`}>
                    PR #{r.pr.number} · {r.pr.state}
                    {r.pr.state === "open" && r.pr.ci !== "none" && (
                      <span className={`ci ci-${r.pr.ci}`}> · CI {r.pr.ci}</span>
                    )}
                  </a>
                ) : r.forge_error ? (
                  <span className="muted" title={r.forge_error}>
                    PR ?
                  </span>
                ) : (
                  <span className="muted">no PR</span>
                )}
              </span>
            ))}
          </div>
          {goal.port_offset != null && (
            <p className="muted small">
              Port offset <span className="mono">{goal.port_offset}</span> (
              <span className="mono">DOCKET_PORT_OFFSET</span>)
            </p>
          )}
          {goal.harness_errors?.map((e) => (
            <p key={e} className="error-text small">
              {e}
            </p>
          ))}
        </div>
        <div className="goal-actions">
          <button className="primary" onClick={() => setStarting(true)} disabled={goal.state !== "active"}>
            Start session
          </button>
          <button onClick={() => setClosing(true)}>Done…</button>
        </div>
      </header>

      <div className="goal-body">
        <div className="session-list">
          {shown.length === 0 && (
            <div className="muted pad small">
              No sessions yet. <button className="link" onClick={() => setStarting(true)}>Start one</button>.
            </div>
          )}
          {shown.map((s) => (
            <button
              key={s.id}
              className={`session-item ${selected?.id === s.id ? "active" : ""} ${s.closed ? "closed" : ""}`}
              onClick={() => onSelectSession(s.id)}
            >
              <div className="session-item-top">
                <span className={`dot act-${s.activity}`} />
                <span className="harness">{harnessLabel[s.harness] ?? s.harness}</span>
                <span className="mono muted small">{s.handle}</span>
              </div>
              <div className="session-item-sub">
                <span className={`act act-${s.activity}`}>{activityLabel[s.activity] ?? s.activity}</span>
                {s.closed && <span className="muted"> · closed</span>}
                {!s.closed && s.stale && <span className="muted"> · last known</span>}
                {!s.closed && readOnly(s) && <span className="muted"> · read-only</span>}
              </div>
              <div className="session-item-preview">{preview(s)}</div>
            </button>
          ))}
          {closed.length > 0 && (
            <button className="link small pad" onClick={() => setShowClosed(!showClosed)}>
              {showClosed ? "Hide" : "Show"} {closed.length} closed session{closed.length === 1 ? "" : "s"}
            </button>
          )}
        </div>
        <div className="session-pane">
          {selected ? (
            <SessionDetail key={selected.id} project={project} session={selected} onChanged={onChanged} />
          ) : (
            <div className="empty muted">
              {session ? "This session is no longer in the goal." : "No session selected."}
            </div>
          )}
        </div>
      </div>

      {starting && (
        <StartSession
          project={project}
          goal={goal}
          onClose={() => setStarting(false)}
          onStarted={(id) => {
            setStarting(false);
            onChanged();
            onSelectSession(id);
          }}
        />
      )}
      {closing && (
        <DoneDialog
          project={project}
          goal={goal}
          onClose={() => setClosing(false)}
          onDone={() => {
            setClosing(false);
            onChanged();
            onClosedGoal();
          }}
        />
      )}
    </div>
  );
}

function preview(s: Session): string {
  if (s.request) return s.request.message;
  if (s.activity === "working" && s.progress?.length) {
    const last = [...s.progress].reverse().find((p) => p.kind === "text");
    if (last && last.kind === "text") return last.text;
    const tool = s.progress[s.progress.length - 1];
    if (tool.kind === "tool") return tool.title;
  }
  if (s.error) return s.error;
  return s.last_message ?? s.waiting_message ?? "";
}
