//! How agents know about docket (docs/specs/awareness.md): the note for bots, and the text of the `dk` skill.

use crate::names::NOTE_VAR;
use crate::paths;
use crate::space::{Kind, Space};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::OnceLock;

/// What every session in a bot is told; it holds no name or ID.
pub const NOTE: &str = "\
You are running as a bot in docket, the user's agentic development environment. docket runs agents in workspaces (folders with git worktrees made from the user's projects) and bots (long-lived agents like you). Its CLI is `dk`, on your PATH.

Use `dk` to create workspaces, to start agents in them, to message other sessions and bots, and to notify the user. Work that belongs in a workspace, that the user should be able to see, or that outlives your turn goes to an agent started with `dk`; for quick help within your turn, your own subagents are fine. Before you first use `dk`, load the `dk` skill, or run `dk skill`, which prints it.";

/// The note's file, once this daemon has written it.
static WRITTEN: OnceLock<PathBuf> = OnceLock::new();

/// Write the note to the state folder for launchers, in one step.
pub fn write_note() -> std::io::Result<()> {
    let path = paths::state_dir().join("note.md");
    let new = path.with_file_name(format!("note.md.{}", std::process::id()));
    let done = std::fs::write(&new, NOTE).and_then(|()| std::fs::rename(&new, &path));
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done?;
    let _ = WRITTEN.set(path);
    Ok(())
}

/// What only the ACP launcher of a session in a bot gets.
pub fn launcher_env(space: &Space) -> Option<(&'static str, &'static PathBuf)> {
    if space.kind != Kind::Bot {
        return None;
    }
    WRITTEN.get().map(|p| (NOTE_VAR, p))
}

/// The parameters of `session/new`, `session/load` or `session/resume`, with the note for a session in a bot whose
/// agent takes a system prompt.
pub fn with_note(space: &Space, takes_system_prompt: bool, mut params: Value) -> Value {
    if space.kind == Kind::Bot && takes_system_prompt {
        params["systemPrompt"] =
            json!({"mode": "append", "content": [{"type": "text", "text": NOTE}]});
    }
    params
}

/// The `dk` skill as it was when `dk` was built, without its frontmatter.
pub fn skill() -> &'static str {
    let text = include_str!("../skills/dk/SKILL.md");
    text.strip_prefix("---\n")
        .and_then(|t| t.split_once("\n---\n"))
        .map_or(text, |(_, body)| body.trim_start())
}
