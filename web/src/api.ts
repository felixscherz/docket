// Types mirror src/view.rs and src/hosted.rs; requests go to dk serve's /api/request.

export type Option_ = { id: string; label: string };

export type AgentRequest = {
  kind: "permission" | "question";
  message: string;
  options: Option_[];
  free_text: boolean;
};

export type Step =
  | { kind: "text"; text: string }
  | { kind: "tool"; id: string; title: string; status: string };

/** One message of a session's conversation, read from its harness's store (src/harness/mod.rs). */
export type Message = {
  id: string;
  role: "you" | "agent" | "notice";
  time: number | null;
  text: string;
  /** The agent's tool calls before this text. */
  tools: { name: string; title: string }[];
};

/** One page of a conversation, oldest first; `before` reads the older page. */
export type HistoryPage = { messages: Message[]; before: string | null; error?: string };

/** A command the agent offers; a prompt `/<name> <input>` invokes it. */
export type AgentCommand = { name: string; description: string; hint: string | null };

export type Session = {
  id: string;
  handle: string;
  harness: string;
  goal: string;
  place: string;
  pane: string | null;
  pid: number | null;
  cwd: string | null;
  activity: string;
  hosted: boolean;
  last_message: string | null;
  waiting_message: string | null;
  request: AgentRequest | null;
  queued: string[];
  error: string | null;
  closed: boolean;
  progress?: Step[];
  /** A hosted session's commands, as its adapter last announced them. */
  commands?: AgentCommand[];
  /** Its harness could not be read just now: this is its last known state. */
  stale?: boolean;
  /** `dk reply` reaches it: docket hosts it, or hosted it and it runs nowhere else. */
  replyable: boolean;
};

export type Pr = {
  number: number;
  state: "open" | "merged" | "closed";
  url: string;
  head_sha: string;
  ci: "passing" | "failing" | "pending" | "none";
};

export type Repo = {
  repo: string;
  branch: string | null;
  pr: Pr | null;
  forge_error: string | null;
  /** Changes since the base: tracked files, committed and not. Null when the base cannot be resolved. */
  changes: Changes | null;
};

export type Changes = { files: number; added: number; removed: number };

export type Goal = {
  slug: string;
  /** Derived from the slug; a prefix of it names the goal on the command line. */
  id: string;
  /** The shortest unique prefix of the ID among the project's open goals, as `dk ls` shows it. */
  handle: string;
  title: string;
  dir: string;
  state: string;
  status: string;
  sessions: Session[];
  repos: Repo[];
  /** Harnesses whose sessions could not be read in this goal's project, one line each. */
  harness_errors?: string[];
  /** DOCKET_PORT_OFFSET for the goal's sessions and setup.sh; null for goals made before offsets. */
  port_offset: number | null;
};

export type Project = { root: string; name: string };

export class ApiError extends Error {
  constructor(
    message: string,
    public status = 200,
  ) {
    super(message);
  }
  get stale() {
    return this.message.startsWith("STALE: ");
  }
  get unauthorized() {
    return this.status === 401;
  }
}

export async function call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  let r: Response;
  try {
    r = await fetch("/api/request", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ cmd, ...args }),
    });
  } catch {
    throw new ApiError("dk serve is not reachable", 0);
  }
  const j = await r.json().catch(() => ({ ok: false, error: `HTTP ${r.status}` }));
  if (!j.ok) throw new ApiError(j.error ?? "request failed", r.status);
  return j.data as T;
}

/** Calls `onChange` whenever dk serve says something may have changed. */
export function subscribe(onChange: () => void, onState: (up: boolean) => void): () => void {
  let es: EventSource | null = null;
  let closed = false;
  let retry: number | undefined;
  const open = () => {
    es = new EventSource("/api/events");
    es.addEventListener("open", () => {
      onState(true);
      onChange();
    });
    es.addEventListener("change", onChange);
    es.onerror = () => {
      onState(false);
      es?.close();
      if (!closed) retry = window.setTimeout(open, 2000);
    };
  };
  open();
  return () => {
    closed = true;
    window.clearTimeout(retry);
    es?.close();
  };
}

/** What a reply answers, so dk serve can refuse it if that changed (see the spec). */
export function requestKey(r: AgentRequest | null): string {
  return r ? `${r.kind}:${r.message}` : "none";
}

export const activityLabel: Record<string, string> = {
  waiting: "Waiting on you",
  unread: "Done, unread",
  working: "Working",
  idle: "Idle",
  interrupted: "Interrupted",
  error: "Error",
  unknown: "Unknown",
};

export const statusLabel: Record<string, string> = {
  "needs-you": "Needs you",
  working: "Working",
  idle: "Idle",
  merged: "Merged",
  incomplete: "Incomplete",
  closing: "Closing",
};

export function placeLabel(s: Session): string {
  switch (s.place) {
    case "hosted":
      return "Hosted by docket";
    case "pane":
      return `TUI in tmux pane ${s.pane ?? ""}`.trim();
    case "terminal":
      return "TUI in a terminal";
    case "background":
      return "Claude Code background";
    case "opencode":
      return s.replyable ? "opencode service · replying loads it in docket" : "opencode service";
    case "ended":
      return s.hosted ? "Not running · replying loads it" : "Not running";
    default:
      return "Unknown";
  }
}

/** Sessions docket cannot reply to: it never hosted them, or they run in a TUI or another harness process. */
export function readOnly(s: Session): boolean {
  return !s.replyable;
}

export const harnessLabel: Record<string, string> = {
  claude: "Claude Code",
  opencode: "opencode",
};
