import { useState } from "react";
import type { Goal, Project } from "./api";
import { call } from "./api";
import { Dialog } from "./Dialog";

type DoneResult = { closed: boolean; reasons?: string[]; notes?: string[]; archive?: string };

export function DoneDialog({
  project,
  goal,
  onClose,
  onDone,
}: {
  project: Project;
  goal: Goal;
  onClose: () => void;
  onDone: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<string[] | null>(null);
  const [result, setResult] = useState<DoneResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function run(force: boolean) {
    setBusy(true);
    setError(null);
    try {
      const r = await call<DoneResult>("done", { project: project.root, slug: goal.slug, force });
      if (r.closed) setResult(r);
      else setRefused(r.reasons ?? []);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }

  if (result) {
    return (
      <Dialog title={`Closed ${goal.slug}`} onClose={onDone}>
        <div className="form">
          {(result.notes ?? []).length > 0 && (
            <ul className="list">
              {result.notes!.map((n, i) => (
                <li key={i}>{n}</li>
              ))}
            </ul>
          )}
          {result.archive && (
            <p className="muted small">
              GOAL.md and the session records are in <code>{result.archive}</code>. Conversations stay in the harness.
            </p>
          )}
          <div className="form-actions">
            <button className="primary" onClick={onDone}>
              OK
            </button>
          </div>
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog title={`Finish ${goal.slug}`} onClose={onClose}>
      <div className="form">
        {refused === null ? (
          <p>
            docket checks for work that would be lost, then stops the goal's sessions, removes its worktrees and
            branches, and archives GOAL.md. Conversations stay in the harness.
          </p>
        ) : (
          <>
            <p>
              <strong>Not closing {goal.slug}:</strong>
            </p>
            <ul className="list warn">
              {refused.map((r, i) => (
                <li key={i}>{r}</li>
              ))}
            </ul>
            <p className="muted small">
              Closing anyway cancels running turns, stops its TUIs, and deletes uncommitted and unpushed work.
            </p>
          </>
        )}
        {error && <div className="notice notice-error">{error}</div>}
        <div className="form-actions">
          <button onClick={onClose} disabled={busy}>
            Cancel
          </button>
          {refused === null ? (
            <button className="primary" onClick={() => run(false)} disabled={busy}>
              {busy ? "Checking…" : "Close goal"}
            </button>
          ) : (
            <button className="danger" onClick={() => run(true)} disabled={busy}>
              {busy ? "Closing…" : "Close anyway"}
            </button>
          )}
        </div>
      </div>
    </Dialog>
  );
}
