import { useEffect, useState } from "react";
import type { Project } from "./api";
import { call } from "./api";
import { Dialog } from "./Dialog";

const slugOk = (s: string) => /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(s);

export function NewGoalDialog({
  project,
  onClose,
  onCreated,
}: {
  project: Project;
  onClose: () => void;
  onCreated: (slug: string) => void;
}) {
  const [slug, setSlug] = useState("");
  const [text, setText] = useState("");
  const [repos, setRepos] = useState<string[] | null>(null);
  const [picked, setPicked] = useState<string[]>([]);
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    call<{ repos: string[] }>("repos", { project: project.root })
      .then((r) => setRepos(r.repos))
      .catch((e) => setError((e as Error).message));
  }, [project.root]);

  async function create() {
    setBusy(true);
    setError(null);
    try {
      await call("new", { project: project.root, slug, text, repos: picked });
      onCreated(slug);
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  }

  const toggle = (r: string) => setPicked((p) => (p.includes(r) ? p.filter((x) => x !== r) : [...p, r]));
  const shown = (repos ?? []).filter((r) => r.toLowerCase().includes(filter.toLowerCase()));

  return (
    <Dialog title={`New goal in ${project.name}`} onClose={onClose} wide>
      <div className="form">
        <label htmlFor="slug">Slug</label>
        <input
          id="slug"
          value={slug}
          autoFocus
          disabled={busy}
          placeholder="ACME-7042"
          onChange={(e) => setSlug(e.target.value.trim())}
        />
        <p className="muted small">The goal's folder and the branch name in every repository.</p>
        {slug && !slugOk(slug) && <div className="error-text small">Letters, digits, '.', '_' and '-' only.</div>}

        <label htmlFor="text">Goal</label>
        <textarea
          id="text"
          rows={7}
          value={text}
          disabled={busy}
          placeholder={"Retry uploads on 503\n\nWhat done looks like, links to the ticket…"}
          onChange={(e) => setText(e.target.value)}
        />
        <p className="muted small">Written to GOAL.md; its first line is the title.</p>

        <label>Repositories</label>
        {repos === null ? (
          <div className="muted small">Loading…</div>
        ) : repos.length === 0 ? (
          <div className="muted small">No repositories in this project's repositories folder.</div>
        ) : (
          <>
            {repos.length > 8 && (
              <input placeholder="Filter…" value={filter} onChange={(e) => setFilter(e.target.value)} />
            )}
            <div className="repo-picker">
              {shown.map((r) => (
                <label key={r} className={`check ${picked.includes(r) ? "on" : ""}`}>
                  <input type="checkbox" checked={picked.includes(r)} onChange={() => toggle(r)} disabled={busy} />
                  <span className="mono">{r}</span>
                </label>
              ))}
            </div>
            <p className="muted small">
              Each gets a worktree on branch <code>{slug || "<slug>"}</code> from its default branch.
              {picked.length === 0 && " Without one, agents have no worktree in the goal."}
            </p>
          </>
        )}
        {error && <div className="notice notice-error">{error}</div>}
        <div className="form-actions">
          <button onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button className="primary" onClick={create} disabled={busy || !slugOk(slug) || !text.trim()}>
            {busy ? "Creating…" : "Create goal"}
          </button>
        </div>
      </div>
    </Dialog>
  );
}
