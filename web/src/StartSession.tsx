import { useCallback, useEffect, useRef, useState } from "react";
import type { Goal, Project } from "./api";
import { call, harnessLabel } from "./api";
import { Dialog } from "./Dialog";
import { useCommandMenu } from "./CommandMenu";

type Started = { id: string; default_prompt: string };

/**
 * Starting a session connects first, then asks for the prompt (see the spec, Web UI),
 * so the harness's commands are known while I write it.
 */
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
  const [started, setStarted] = useState<Started | null>(null);
  const [prompt, setPrompt] = useState("");
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  // Kept across StrictMode's second mount, so one dialog starts one session.
  const startedFor = useRef<number | null>(null);
  const abandoned = useRef(false);
  const sent = useRef(false);

  useEffect(() => {
    call<{ harness: string }>("repos", { project: project.root })
      .then((r) => setHarness(r.harness))
      .catch(() => {});
  }, [project.root]);

  useEffect(() => {
    if (startedFor.current === attempt) return;
    startedFor.current = attempt;
    call<Started>("start", { project: project.root, slug: goal.slug })
      .then((r) => {
        // Cancelled while it connected: close what was started.
        if (abandoned.current) call("close", { project: project.root, session: r.id }).catch(() => {});
        else setStarted(r);
      })
      .catch((e) => setError((e as Error).message));
  }, [attempt, project.root, goal.slug]);

  const cancel = useCallback(() => {
    abandoned.current = true;
    if (started && !sent.current) call("close", { project: project.root, session: started.id }).catch(() => {});
    onClose();
  }, [started, project.root, onClose]);

  const commands = goal.sessions.find((s) => s.id === started?.id)?.commands ?? [];
  const menu = useCommandMenu(prompt, setPrompt, commands, "below");

  async function send() {
    if (!started || sending) return;
    setSending(true);
    setError(null);
    try {
      await call("reply", {
        project: project.root,
        session: started.id,
        text: prompt.trim() ? prompt : started.default_prompt,
        expect: "none",
      });
      sent.current = true;
      onStarted(started.id);
    } catch (e) {
      setError((e as Error).message);
      setSending(false);
    }
  }

  const name = harness ? harnessLabel[harness] ?? harness : "the project's harness";
  return (
    <Dialog title={`Start a session on ${goal.slug}`} onClose={cancel}>
      <div className="form">
        <p className="muted small">
          {started ? (
            <>
              Connected to {name}, this project's harness.
              {commands.length > 0 && (
                <>
                  {" "}
                  Type <code>/</code> for its commands and skills.
                </>
              )}
            </>
          ) : error ? (
            <>{name} did not start.</>
          ) : (
            <>
              <span className="spinner small" /> Starting {name}…
            </>
          )}
        </p>
        <label htmlFor="prompt">Prompt</label>
        {menu.wrap(
          <textarea
            id="prompt"
            rows={6}
            value={prompt}
            disabled={sending}
            autoFocus
            placeholder="Leave empty to have it read GOAL.md and work toward the goal."
            onChange={(e) => setPrompt(e.target.value)}
            onKeyDown={(e) => {
              if (menu.onKeyDown(e)) return;
              if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) send();
            }}
          />,
        )}
        <p className="muted small">
          docket hosts it: you follow and answer it here. Cancelling closes it. To work in the TUI instead, run{" "}
          <code>dk run {goal.slug} --tui</code>.
        </p>
        {error && <div className="notice notice-error pre">{error}</div>}
        <div className="form-actions">
          <button onClick={cancel} disabled={sending}>
            Cancel
          </button>
          {error && !started ? (
            <button
              className="primary"
              onClick={() => {
                setError(null);
                setAttempt((a) => a + 1);
              }}
            >
              Try again
            </button>
          ) : (
            <button className="primary" onClick={send} disabled={!started || sending}>
              {sending ? "Sending…" : started ? "Send" : "Connecting…"}
            </button>
          )}
        </div>
      </div>
    </Dialog>
  );
}
