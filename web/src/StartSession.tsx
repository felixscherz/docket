import { useEffect, useState } from "react";
import type { Goal, Project } from "./api";
import { call, harnessLabel } from "./api";
import { Dialog } from "./Dialog";

export function StartSession({
  project,
  goal,
  onClose,
  onStarted,
}: {
  project: Project;
  goal: Goal;
  onClose: () => void;
  onStarted: (id: string) => void;
}) {
  const [harness, setHarness] = useState<string>("");
  const [prompt, setPrompt] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    call<{ harness: string }>("repos", { project: project.root })
      .then((r) => setHarness((h) => h || r.harness))
      .catch(() => setHarness((h) => h || "claude"));
  }, [project.root]);

  async function start() {
    setBusy(true);
    setError(null);
    try {
      const r = await call<{ id: string }>("run", {
        project: project.root,
        slug: goal.slug,
        harness,
        prompt,
      });
      onStarted(r.id);
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  }

  return (
    <Dialog title={`Start a session on ${goal.slug}`} onClose={onClose}>
      <div className="form">
        <label>Harness</label>
        <div className="segmented">
          {["claude", "opencode"].map((h) => (
            <button key={h} className={harness === h ? "on" : ""} onClick={() => setHarness(h)} disabled={busy}>
              {harnessLabel[h]}
            </button>
          ))}
        </div>
        <label htmlFor="prompt">Prompt</label>
        <textarea
          id="prompt"
          rows={6}
          value={prompt}
          disabled={busy}
          autoFocus
          placeholder="Leave empty to have it read GOAL.md and work toward the goal."
          onChange={(e) => setPrompt(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) start();
          }}
        />
        <p className="muted small">
          docket hosts it: you follow and answer it here. To work in the TUI instead, run{" "}
          <code>dk run {goal.slug} --tui</code>.
        </p>
        {error && <div className="notice notice-error">{error}</div>}
        <div className="form-actions">
          <button onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button className="primary" onClick={start} disabled={busy || !harness}>
            {busy ? "Starting…" : "Start"}
          </button>
        </div>
      </div>
    </Dialog>
  );
}
