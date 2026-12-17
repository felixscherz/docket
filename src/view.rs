//! What `dk serve` reports about goals and sessions, and how the CLI prints it.

use crate::forge::Pr;
use crate::project::Request;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionView {
    pub id: String,
    pub handle: String,
    pub harness: String,
    pub goal: String,
    /// `hosted`, `pane`, `terminal`, `background`, `opencode`, or `ended`.
    pub place: String,
    pub pane: Option<String>,
    pub pid: Option<i64>,
    /// The session's working directory, where it must be resumed.
    pub cwd: Option<String>,
    /// `working`, `waiting`, `unread`, `idle`, `interrupted`, `error`, or `unknown`.
    pub activity: String,
    pub hosted: bool,
    pub last_message: Option<String>,
    pub waiting_message: Option<String>,
    pub request: Option<Request>,
    pub queued: Vec<String>,
    pub error: Option<String>,
    /// Closed with `dk close`: hidden from `dk show` and left out of the goal's status.
    #[serde(default)]
    pub closed: bool,
    /// A hosted session's running (or last) turn: its text and tool calls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub progress: Vec<crate::hosted::Step>,
    /// A hosted session's commands, as its adapter last announced them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<crate::hosted::AgentCommand>,
    /// Its harness could not be read just now: this is its last known state.
    #[serde(default)]
    pub stale: bool,
    /// `dk reply` reaches it: docket hosts it, or hosted it and it runs nowhere else.
    #[serde(default)]
    pub replyable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoView {
    pub repo: String,
    pub branch: Option<String>,
    pub pr: Option<Pr>,
    /// None when the forge answered; otherwise why it did not, and the age of what is shown.
    pub forge_error: Option<String>,
    /// Changes since the base; None when the base cannot be resolved.
    #[serde(default)]
    pub changes: Option<crate::workspace::Changes>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalView {
    pub slug: String,
    /// The goal's ID, derived from its slug (`project::goal_id`).
    #[serde(default)]
    pub id: String,
    /// The shortest unique prefix of the ID among the project's open goals; what `dk ls` shows.
    #[serde(default)]
    pub handle: String,
    pub title: String,
    pub dir: String,
    /// `creating`, `active`, or `closing`.
    pub state: String,
    /// `needs-you`, `working`, `idle`, `merged`, `incomplete`, or `closing`.
    pub status: String,
    pub sessions: Vec<SessionView>,
    pub repos: Vec<RepoView>,
    /// Harnesses whose sessions could not be read in this goal's project, one line each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harness_errors: Vec<String>,
    /// Added to the ports of the goal's dev servers (`DOCKET_PORT_OFFSET`); None for goals made before offsets.
    #[serde(default)]
    pub port_offset: Option<u32>,
}

/// A change summary as `dk ls` and `dk show` print it: `+12 -3 (2 files)`, or `?`.
pub fn changes_cell(c: &Option<crate::workspace::Changes>) -> String {
    match c {
        None => "?".into(),
        Some(c) if c.files == 0 => "no changes".into(),
        Some(c) => format!(
            "+{} -{} ({} file{})",
            c.added,
            c.removed,
            c.files,
            if c.files == 1 { "" } else { "s" }
        ),
    }
}

pub fn needs_you(activity: &str) -> bool {
    matches!(activity, "waiting" | "unread" | "interrupted" | "error")
}

impl GoalView {
    pub fn derive_status(&mut self) {
        self.status = match self.state.as_str() {
            "creating" => "incomplete".into(),
            "closing" => "closing".into(),
            _ => {
                let ci_red = self.repos.iter().any(|r| {
                    r.pr.as_ref()
                        .map(|p| p.ci == "failing" && p.state == "open")
                        .unwrap_or(false)
                });
                let prs: Vec<&Pr> = self.repos.iter().filter_map(|r| r.pr.as_ref()).collect();
                let open: Vec<&SessionView> = self.sessions.iter().filter(|s| !s.closed).collect();
                if ci_red || open.iter().any(|s| needs_you(&s.activity)) {
                    "needs-you".into()
                } else if open.iter().any(|s| s.activity == "working") {
                    "working".into()
                } else if !prs.is_empty() && prs.iter().all(|p| p.state == "merged") {
                    "merged".into()
                } else {
                    "idle".into()
                }
            }
        };
    }
}

fn activity_label(a: &str) -> &'static str {
    match a {
        "working" => "◐ working",
        "waiting" => "● waiting on you",
        "unread" => "✓ done, unread",
        "idle" => "· idle",
        "interrupted" => "! interrupted",
        "error" => "✗ error",
        _ => "? unknown",
    }
}

fn status_label(s: &str) -> &'static str {
    match s {
        "needs-you" => "● needs you",
        "working" => "◐ working",
        "merged" => "✓ merged",
        "incomplete" => "! incomplete",
        "closing" => "… closing",
        _ => "· idle",
    }
}

fn place_label(s: &SessionView) -> String {
    match (s.place.as_str(), &s.pane) {
        ("pane", Some(p)) => format!("pane {p}"),
        ("hosted", _) => "hosted by docket".into(),
        ("background", _) => format!("{} background", s.harness),
        ("terminal", _) => "terminal (no tmux pane)".into(),
        ("opencode", _) => "opencode service".into(),
        (p, _) => p.into(),
    }
}

fn pr_cell(r: &RepoView) -> (String, String) {
    match (&r.pr, &r.forge_error) {
        (Some(p), err) => {
            let mark = if err.is_some() { "*" } else { "" };
            let state = match p.state.as_str() {
                "merged" => " merged",
                "closed" => " closed",
                _ => "",
            };
            let ci = match p.ci.as_str() {
                "passing" => "✓",
                "failing" => "✗ red",
                "pending" => "…",
                _ => "–",
            };
            (format!("#{}{state}{mark}", p.number), format!("{ci}{mark}"))
        }
        (None, Some(_)) => ("?".into(), "?".into()),
        (None, None) => ("–".into(), "–".into()),
    }
}

fn session_summary(g: &GoalView) -> String {
    if g.sessions.iter().all(|s| s.closed) {
        return "–".into();
    }
    let order = [
        "waiting",
        "interrupted",
        "error",
        "unread",
        "working",
        "idle",
        "unknown",
    ];
    let mut parts = Vec::new();
    for a in order {
        let n = g
            .sessions
            .iter()
            .filter(|s| !s.closed && s.activity == a && !(a == "idle" && s.place == "ended"))
            .count();
        if n > 0 {
            let label = activity_label(a);
            parts.push(if n > 1 {
                format!("{label} ({n})")
            } else {
                label.to_string()
            });
        }
    }
    if parts.is_empty() {
        let ended = g.sessions.len();
        return format!("{ended} ended");
    }
    parts.join(", ")
}

pub fn render_ls(goals: &[GoalView]) -> String {
    if goals.is_empty() {
        return "No goals. Start one with `dk new <slug> <text> --repo <repo>`.\n".into();
    }
    let mut rows = vec![[
        "ID".to_string(),
        "GOAL".into(),
        "STATUS".into(),
        "SESSIONS".into(),
        "PR".into(),
        "CI".into(),
        "CHANGES".into(),
        "TITLE".into(),
    ]];
    for g in goals {
        let (prs, cis): (Vec<String>, Vec<String>) = g
            .repos
            .iter()
            .filter(|r| r.pr.is_some() || r.forge_error.is_some())
            .map(pr_cell)
            .unzip();
        rows.push([
            g.handle.clone(),
            g.slug.clone(),
            status_label(&g.status).into(),
            session_summary(g),
            if prs.is_empty() {
                "–".into()
            } else {
                prs.join(" ")
            },
            if cis.is_empty() {
                "–".into()
            } else {
                cis.join(" ")
            },
            changes_summary(g),
            g.title.clone(),
        ]);
    }
    let widths: Vec<usize> = (0..8)
        .map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0))
        .collect();
    let mut out = String::new();
    for r in rows {
        let line: Vec<String> = (0..8)
            .map(|i| {
                if i == 7 {
                    r[i].clone()
                } else {
                    format!("{:w$}", r[i], w = widths[i])
                }
            })
            .collect();
        out.push_str(line.join("  ").trim_end());
        out.push('\n');
    }
    if goals
        .iter()
        .any(|g| g.repos.iter().any(|r| r.forge_error.is_some()))
    {
        out.push_str("* or ?: the forge did not answer; shown is the last known state, if any.\n");
    }
    let mut errors: Vec<&String> = goals.iter().flat_map(|g| &g.harness_errors).collect();
    errors.dedup();
    for e in errors {
        out.push_str(&format!("{e}\n"));
    }
    out
}

fn indent(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = lines
        .iter()
        .take(max_lines)
        .map(|l| format!("    {l}"))
        .collect();
    if lines.len() > max_lines {
        out.push(format!("    … ({} more lines)", lines.len() - max_lines));
    }
    out.join("\n")
}

pub fn render_session(s: &SessionView) -> String {
    let mut out = format!(
        "{:<9} {:<10} {:<18} {}{}\n",
        s.harness,
        s.handle,
        activity_label(&s.activity),
        place_label(s),
        match (s.closed, s.stale) {
            (true, _) => "  (closed)",
            (_, true) => "  (last known)",
            _ => "",
        }
    );
    if let Some(r) = &s.request {
        out.push_str(&format!(
            "  {}:\n{}\n",
            if r.kind == "permission" {
                "asks permission"
            } else {
                "asks"
            },
            indent(&r.message, 20)
        ));
        for (i, o) in r.options.iter().enumerate() {
            out.push_str(&format!("    {}. {}\n", i + 1, o.label));
        }
        if r.free_text {
            out.push_str("    (or answer in your own words)\n");
        }
        out.push_str(&format!(
            "  answer with: dk reply {} <number{}>\n",
            s.handle,
            if r.free_text { " or text" } else { "" }
        ));
    } else if let Some(w) = &s.waiting_message {
        out.push_str(&format!("  waiting: {w}\n"));
    }
    if let Some(e) = &s.error {
        out.push_str(&format!("  error: {e}\n"));
    }
    if let Some(m) = &s.last_message {
        if s.request.is_some() || s.waiting_message.is_some() {
            out.push_str("  last message:\n");
        }
        out.push_str(&format!("{}\n", indent(m, 12)));
    }
    for q in &s.queued {
        out.push_str(&format!("  queued: {q}\n"));
    }
    out
}

/// The goal's change summaries for `dk ls`: `+12 -3`, per repository when it has several.
fn changes_summary(g: &GoalView) -> String {
    let cell = |c: &Option<crate::workspace::Changes>| match c {
        None => "?".to_string(),
        Some(c) if c.files == 0 => "–".into(),
        Some(c) => format!("+{} -{}", c.added, c.removed),
    };
    match g.repos.as_slice() {
        [] => "–".into(),
        [r] => cell(&r.changes),
        rs => rs
            .iter()
            .map(|r| format!("{} {}", r.repo, cell(&r.changes)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// A goal and its sessions; closed sessions only with `all`, else as a count.
pub fn render_goal(g: &GoalView, all: bool) -> String {
    let mut out = format!(
        "{}  {}  {}\n{}\n",
        g.slug,
        status_label(&g.status),
        g.title,
        g.dir
    );
    for r in &g.repos {
        let branch = r.branch.clone().unwrap_or_else(|| "(no branch)".into());
        let pr = match &r.pr {
            Some(p) => format!("PR #{} {} CI {}  {}", p.number, p.state, p.ci, p.url),
            None if r.forge_error.is_some() => "PR ?".into(),
            None => "no PR".into(),
        };
        out.push_str(&format!(
            "  {}  {}  {}  {}\n",
            r.repo,
            branch,
            changes_cell(&r.changes),
            pr
        ));
        if let Some(e) = &r.forge_error {
            out.push_str(&format!("    forge: {e}\n"));
        }
    }
    if let Some(o) = g.port_offset {
        out.push_str(&format!("  port offset {o} (DOCKET_PORT_OFFSET)\n"));
    }
    for e in &g.harness_errors {
        out.push_str(&format!("  {e}\n"));
    }
    out.push('\n');
    if g.sessions.is_empty() {
        out.push_str("No sessions. Start one with `dk run ");
        out.push_str(&g.slug);
        out.push_str("`.\n");
    }
    for s in g.sessions.iter().filter(|s| all || !s.closed) {
        out.push_str(&render_session(s));
        out.push('\n');
    }
    let closed = g.sessions.iter().filter(|s| s.closed).count();
    if closed > 0 && !all {
        out.push_str(&format!(
            "{closed} closed session{}; `dk show {} --all` lists {}.\n",
            if closed == 1 { "" } else { "s" },
            g.slug,
            if closed == 1 { "it" } else { "them" }
        ));
    }
    out
}
