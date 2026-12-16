import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { AgentRequest, HistoryPage, Message, Project, Session, Step } from "./api";
import { ApiError, activityLabel, call, harnessLabel, placeLabel, readOnly, requestKey } from "./api";
import { Markdown } from "./Markdown";
import { useCommandMenu } from "./CommandMenu";

/** A draft kept in the browser per session until it is sent (survives reloads). */
function useDraft(key: string): [string, (v: string) => void] {
  const [v, setV] = useState(() => localStorage.getItem(key) ?? "");
  const set = (x: string) => {
    setV(x);
    if (x) localStorage.setItem(key, x);
    else localStorage.removeItem(key);
  };
  return [v, set];
}

type Conversation = {
  messages: Message[];
  before: string | null;
  error: string | null;
  loaded: boolean;
  loadingOlder: boolean;
};

const EMPTY: Conversation = { messages: [], before: null, error: null, loaded: false, loadingOlder: false };

/**
 * The session's conversation from its harness's store: the newest page, read again when the session changes
 * and every few seconds while a session docket does not host works; older pages on request.
 */
function useConversation(root: string, s: Session): [Conversation, () => void] {
  const [c, setC] = useState<Conversation>(EMPTY);
  const idRef = useRef(s.id);

  useEffect(() => {
    if (idRef.current !== s.id) {
      idRef.current = s.id;
      setC(EMPTY);
    }
    let live = true;
    const load = () =>
      call<HistoryPage>("history", { project: root, session: s.id, limit: 50 })
        .then((p) => {
          if (!live || idRef.current !== s.id) return;
          setC((old) => {
            // Keep older pages already loaded, up to where the new page starts.
            const first = p.messages[0]?.id;
            const at = first ? old.messages.findIndex((m) => m.id === first) : -1;
            const keep = at > 0 ? old.messages.slice(0, at) : [];
            return {
              messages: [...keep, ...p.messages],
              before: at > 0 ? old.before : p.before,
              error: p.error ?? null,
              loaded: true,
              loadingOlder: false,
            };
          });
        })
        .catch((e: Error) => live && setC((old) => ({ ...old, error: e.message, loaded: true })));
    load();
    const follow = s.place !== "hosted" && (s.activity === "working" || s.activity === "waiting");
    const t = follow ? window.setInterval(load, 3000) : undefined;
    return () => {
      live = false;
      window.clearInterval(t);
    };
  }, [root, s.id, s.place, s.activity, s.last_message, s.queued.length]);

  const older = () => {
    if (!c.before || c.loadingOlder) return;
    setC((old) => ({ ...old, loadingOlder: true }));
    call<HistoryPage>("history", { project: root, session: s.id, limit: 50, before: c.before })
      .then((p) =>
        setC((old) => ({
          ...old,
          messages: [...p.messages.filter((m) => !old.messages.some((o) => o.id === m.id)), ...old.messages],
          before: p.before,
          loadingOlder: false,
        })),
      )
      .catch(() => setC((old) => ({ ...old, loadingOlder: false })));
  };
  return [c, older];
}

export function SessionDetail({
  project,
  session: s,
  onChanged,
}: {
  project: Project;
  session: Session;
  onChanged: () => void;
}) {
  const ro = readOnly(s);
  const busy = s.activity === "working" || s.activity === "waiting";
  const [notice, setNotice] = useState<{ kind: "error" | "stale" | "ok"; text: string } | null>(null);
  const [pending, setPending] = useState(false);
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const [conv, loadOlder] = useConversation(project.root, s);
  const conversation = conv.loaded && !conv.error;

  // Opening a session marks it read (the goal list does not).
  const seenFor = useRef<string | null>(null);
  useEffect(() => {
    const mark = () => {
      const key = `${s.id}:${s.last_message ?? ""}`;
      if (s.activity !== "unread" || document.visibilityState !== "visible" || seenFor.current === key) return;
      seenFor.current = key;
      call("seen", { project: project.root, session: s.id }).catch(() => {});
    };
    mark();
    document.addEventListener("visibilitychange", mark);
    return () => document.removeEventListener("visibilitychange", mark);
  }, [s.id, s.activity, s.last_message, project.root]);

  // Follow the stream while the turn runs, unless I scrolled up to read.
  const steps = s.progress ?? [];
  const lastLen = steps.length + (steps.at(-1)?.kind === "text" ? (steps.at(-1) as { text: string }).text.length : 0);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stick.current && s.activity === "working") el.scrollTop = el.scrollHeight;
  }, [lastLen, s.activity]);

  // New messages at the bottom follow, unless I scrolled up; older ones loaded above keep my place.
  const lastId = conv.messages.at(-1)?.id;
  const firstId = conv.messages[0]?.id;
  const heightBefore = useRef(0);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [lastId, conv.messages.at(-1)?.text.length, conv.loaded]);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && heightBefore.current) {
      el.scrollTop += el.scrollHeight - heightBefore.current;
      heightBefore.current = 0;
    }
  }, [firstId]);
  useEffect(() => {
    stick.current = true;
  }, [s.id]);

  async function act(cmd: string, args: Record<string, unknown>, ok?: string) {
    setPending(true);
    setNotice(null);
    try {
      const r = await call<{ result?: string }>(cmd, { project: project.root, session: s.id, ...args });
      const text = ok ?? r?.result;
      if (text && text !== "sent" && text !== "answered") setNotice({ kind: "ok", text });
      onChanged();
      return true;
    } catch (e) {
      const err = e as ApiError;
      setNotice({
        kind: err.stale ? "stale" : "error",
        text: err.stale ? err.message.replace(/^STALE: /, "") : err.message,
      });
      onChanged();
      return false;
    } finally {
      setPending(false);
    }
  }

  const reply = (text: string, answering: AgentRequest | null) =>
    act("reply", { text, expect: requestKey(answering) });

  const turnEnded = s.activity !== "working" && s.activity !== "waiting";
  const finalText = s.last_message?.trim() ?? "";
  // After a turn, the timeline ends with the final message: show it once, prominently.
  const timeline = turnEnded && finalText ? dropFinal(steps, finalText) : steps;
  // With the conversation shown, a hosted turn's live progress follows it while the turn runs;
  // once it ends, the conversation has the turn.
  const hostedBusy = s.place === "hosted" && !turnEnded;
  const convHasAgent = conv.messages.some((m) => m.role === "agent");

  return (
    <div className="session">
      <header className="session-head">
        <div className="session-head-main">
          <span className={`dot act-${s.activity}`} />
          <strong>{harnessLabel[s.harness] ?? s.harness}</strong>
          <Copy text={s.id} label={s.handle} />
          <span className={`pill act-${s.activity}`}>{activityLabel[s.activity] ?? s.activity}</span>
          <span className="muted small">{placeLabel(s)}</span>
          {s.closed && <span className="pill">Closed</span>}
        </div>
        <div className="session-actions">
          {s.place === "hosted" && busy && (
            <button disabled={pending} onClick={() => act("cancel", {}, "Cancelled the running turn.")}>
              Cancel turn
            </button>
          )}
          {!s.closed && (
            <button
              disabled={pending}
              title="Finished with it: docket stops hosting it and hides it. Nothing is deleted."
              onClick={() => {
                if (busy && s.place === "hosted") {
                  if (confirm("A turn is running. Cancel it and close the session?"))
                    act("close", { cancel: true }, "Closed.");
                } else act("close", {}, "Closed.");
              }}
            >
              Close
            </button>
          )}
        </div>
      </header>

      <div
        className="session-scroll"
        ref={scroller}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
        }}
      >
        {ro && (
          <div className="banner">
            <div>
              <strong>Read-only here.</strong> This session runs in{" "}
              {s.place === "ended" ? "no docket-hosted process" : placeLabel(s).replace(/^TUI/, "a TUI")}; answer it
              there.
            </div>
            <Copy text={`dk open ${s.handle}`} label={`dk open ${s.handle}`} />
          </div>
        )}
        {s.closed && !ro && (
          <div className="banner muted">Closed. Replying loads it again and reopens it.</div>
        )}
        {s.error && (
          <div className="card error">
            <div className="card-label">Error</div>
            <pre className="wrap">{s.error}</pre>
          </div>
        )}
        {s.activity === "interrupted" && (
          <div className="card warn">
            Its turn was cut off (the adapter or dk serve stopped). Reply to load it again and continue.
          </div>
        )}

        {conversation ? (
          <>
            {conv.before && (
              <button
                className="link small timeline-toggle"
                disabled={conv.loadingOlder}
                onClick={() => {
                  heightBefore.current = scroller.current?.scrollHeight ?? 0;
                  loadOlder();
                }}
              >
                {conv.loadingOlder ? "Loading…" : "▴ Earlier messages"}
              </button>
            )}
            {conv.messages.map((m) => (
              <MessageView key={m.id} m={m} />
            ))}
            {hostedBusy && timeline.length > 0 && <Timeline steps={timeline} live={s.activity === "working"} collapsed={false} />}
            {s.activity === "working" && (!hostedBusy || steps.length === 0) && (
              <div className="working muted">
                <span className="spinner" /> Working…
              </div>
            )}
            {!convHasAgent && finalText && turnEnded && (
              <div className="card message">
                <div className="card-label">Latest message</div>
                <Markdown text={finalText} />
              </div>
            )}
            {conv.messages.length === 0 && !finalText && turnEnded && !s.error && (
              <div className="muted pad">No message yet.</div>
            )}
          </>
        ) : (
          <>
            {conv.error && <div className="muted small">Conversation unavailable: {conv.error}</div>}
            {timeline.length > 0 && (
              <Timeline steps={timeline} live={s.activity === "working"} collapsed={turnEnded && !!finalText} />
            )}
            {s.activity === "working" && steps.length === 0 && (
              <div className="working muted">
                <span className="spinner" /> Working…
              </div>
            )}

            {finalText && (turnEnded || s.activity === "waiting") && (
              <div className="card message">
                <div className="card-label">{s.activity === "waiting" ? "Last message" : "Latest message"}</div>
                <Markdown text={finalText} />
              </div>
            )}
            {!finalText && turnEnded && steps.length === 0 && !s.error && conv.loaded && (
              <div className="muted pad">No message yet.</div>
            )}
          </>
        )}

        {s.request && <RequestCard s={s} disabled={pending || ro} onAnswer={(t) => reply(t, s.request)} />}
        {!s.request && s.waiting_message && (
          <div className="card warn">
            <div className="card-label">Waiting on you</div>
            <Markdown text={s.waiting_message} />
          </div>
        )}

        {s.queued.length > 0 && (
          <div className="card">
            <div className="card-label">Queued, sent when the turn ends</div>
            {s.queued.map((q, i) => (
              <div key={i} className="queued">
                {q}
              </div>
            ))}
          </div>
        )}
      </div>

      {notice && (
        <div className={`notice notice-${notice.kind}`}>
          {notice.kind === "stale" && <strong>Not sent: </strong>}
          {notice.text}
          {notice.kind === "stale" && " Your text is kept below."}
          <button className="ghost small" onClick={() => setNotice(null)}>
            ×
          </button>
        </div>
      )}
      {!ro && !s.request && <Composer s={s} disabled={pending} onSend={(t) => reply(t, null)} />}
    </div>
  );
}

function MessageView({ m }: { m: Message }) {
  const [open, setOpen] = useState(false);
  const when = m.time ? new Date(m.time).toLocaleString() : undefined;
  if (m.role === "notice") {
    return (
      <div className="msg-notice muted small" title={when}>
        {m.text}
      </div>
    );
  }
  if (m.role === "you") {
    return (
      <div className="msg msg-you" title={when}>
        <div className="card-label">You</div>
        <div className="msg-you-text">{m.text}</div>
      </div>
    );
  }
  const n = m.tools.length;
  return (
    <div className="msg msg-agent" title={when}>
      {n > 0 && (
        <button className="link small timeline-toggle" onClick={() => setOpen(!open)}>
          {open ? "▾" : "▸"} {n} tool call{n === 1 ? "" : "s"}
        </button>
      )}
      {open && (
        <div className="tools">
          {m.tools.map((t, i) => (
            <div key={i} className="tool">
              <span className="tool-icon">·</span>
              <span className="tool-name">{t.name}</span>
              <span className="tool-title">{t.title}</span>
            </div>
          ))}
        </div>
      )}
      {m.text && (
        <div className="card message">
          <Markdown text={m.text} />
        </div>
      )}
    </div>
  );
}

function dropFinal(steps: Step[], final: string): Step[] {
  const last = steps.at(-1);
  if (last?.kind === "text" && last.text.trim() === final) return steps.slice(0, -1);
  return steps;
}

function Timeline({ steps, live, collapsed }: { steps: Step[]; live: boolean; collapsed: boolean }) {
  const [open, setOpen] = useState(!collapsed);
  useEffect(() => setOpen(!collapsed), [collapsed]);
  const tools = steps.filter((x) => x.kind === "tool").length;
  if (!open) {
    return (
      <button className="link small timeline-toggle" onClick={() => setOpen(true)}>
        ▸ What it did this turn ({tools} tool call{tools === 1 ? "" : "s"})
      </button>
    );
  }
  return (
    <div className="timeline">
      {collapsed && (
        <button className="link small timeline-toggle" onClick={() => setOpen(false)}>
          ▾ What it did this turn
        </button>
      )}
      {groupTools(steps).map((g, i) =>
        g.kind === "text" ? (
          <div key={i} className="step-text">
            <Markdown text={g.text} />
          </div>
        ) : (
          <ToolGroup key={i} tools={g.tools} live={live && i === groupTools(steps).length - 1} />
        ),
      )}
      {live && (
        <div className="working muted">
          <span className="spinner" /> Working…
        </div>
      )}
    </div>
  );
}

type Tool = Extract<Step, { kind: "tool" }>;
type Group = { kind: "text"; text: string } | { kind: "tools"; tools: Tool[] };

function groupTools(steps: Step[]): Group[] {
  const out: Group[] = [];
  for (const s of steps) {
    if (s.kind === "text") {
      if (s.text.trim()) out.push({ kind: "text", text: s.text });
    } else {
      const last = out.at(-1);
      if (last?.kind === "tools") last.tools.push(s);
      else out.push({ kind: "tools", tools: [s] });
    }
  }
  return out;
}

function ToolGroup({ tools, live }: { tools: Tool[]; live: boolean }) {
  const [open, setOpen] = useState(false);
  const shown = open || tools.length <= 3 ? tools : tools.slice(-3);
  return (
    <div className="tools">
      {!open && tools.length > 3 && (
        <button className="link small" onClick={() => setOpen(true)}>
          {tools.length - 3} more tool call{tools.length - 3 === 1 ? "" : "s"}
        </button>
      )}
      {shown.map((t, i) => (
        <div key={t.id + i} className={`tool tool-${t.status}`}>
          <span className="tool-icon">{icon(t.status, live && i === shown.length - 1)}</span>
          <span className="tool-title">{t.title}</span>
        </div>
      ))}
    </div>
  );
}

function icon(status: string, last: boolean) {
  if (status === "completed") return "✓";
  if (status === "failed") return "✗";
  if (last || status === "in_progress") return <span className="spinner small" />;
  return "·";
}

function RequestCard({ s, disabled, onAnswer }: { s: Session; disabled: boolean; onAnswer: (t: string) => Promise<boolean> }) {
  const r = s.request!;
  const [text, setText] = useDraft(`docket:answer:${s.id}`);
  return (
    <div className="card ask">
      <div className="card-label">{r.kind === "permission" ? "Asks permission" : "Asks you"}</div>
      <Markdown text={r.message} />
      {r.options.length > 0 && (
        <div className="options">
          {r.options.map((o, i) => (
            <button
              key={o.id}
              className={i === 0 ? "primary" : ""}
              disabled={disabled}
              onClick={() => onAnswer(String(i + 1))}
            >
              <span className="opt-n">{i + 1}</span> {o.label}
            </button>
          ))}
        </div>
      )}
      {r.kind === "question" && r.free_text && (
        <div className="answer">
          <textarea
            value={text}
            placeholder="Or answer in your own words…"
            rows={3}
            disabled={disabled}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && text.trim()) {
                e.preventDefault();
                onAnswer(text).then((ok) => ok && setText(""));
              }
            }}
          />
          <button
            className="primary"
            disabled={disabled || !text.trim()}
            onClick={() => onAnswer(text).then((ok) => ok && setText(""))}
          >
            Answer
          </button>
        </div>
      )}
    </div>
  );
}

function Composer({ s, disabled, onSend }: { s: Session; disabled: boolean; onSend: (t: string) => Promise<boolean> }) {
  const [text, setText] = useDraft(`docket:draft:${s.id}`);
  const working = s.activity === "working";
  const commands = s.commands ?? [];
  const menu = useCommandMenu(text, setText, commands, "above");
  const send = () => {
    if (!text.trim()) return;
    onSend(text).then((ok) => ok && setText(""));
  };
  const hint = commands.length > 0 ? "  / for commands" : "";
  return (
    <div className="composer">
      {menu.wrap(
        <textarea
          value={text}
          rows={Math.min(12, Math.max(3, text.split("\n").length + 1))}
          placeholder={
            working ? "Reply… it is queued until the turn ends" : `Reply to the agent…  (⌘↵ to send)${hint}`
          }
          disabled={disabled}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (menu.onKeyDown(e)) return;
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              send();
            }
          }}
        />,
      )}
      <div className="composer-bar">
        <span className="muted small">
          {s.place !== "hosted" ? "Sending loads the session again first." : "Markdown is fine. Drafts are kept until sent."}
        </span>
        <button className="primary" disabled={disabled || !text.trim()} onClick={send}>
          {working ? "Queue" : "Send"}
        </button>
      </div>
    </div>
  );
}

function Copy({ text, label }: { text: string; label: string }) {
  const [done, setDone] = useState(false);
  return (
    <button
      className="copy mono small"
      title={`Copy ${text}`}
      onClick={() => {
        navigator.clipboard?.writeText(text);
        setDone(true);
        setTimeout(() => setDone(false), 1200);
      }}
    >
      {done ? "copied" : label}
    </button>
  );
}
