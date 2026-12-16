//! The Claude Code hook (`dk hook claude`) and installing it (`dk setup`).
//!
//! The hook exits quickly and successfully in every case: outside a goal, without `dk serve`
//! running, or on any error. It never starts `dk serve`.

use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::io::{IsTerminal, Read, Write};
use std::time::Duration;

const EVENTS: &[(&str, Option<&str>)] = &[
    ("Notification", None),
    ("UserPromptSubmit", None),
    ("Stop", None),
    ("PostToolUse", None),
    ("PreToolUse", Some("AskUserQuestion")),
];

pub fn run_hook() -> i32 {
    let mut input = String::new();
    let _ = std::io::stdin().take(1 << 20).read_to_string(&mut input);
    let Ok(v) = serde_json::from_str::<Value>(&input) else {
        return 0;
    };
    let cwd = v["cwd"].as_str().unwrap_or("");
    // Only sessions inside a goal folder of a Claude Code project matter; skip the socket otherwise.
    let in_goal = crate::project::Project::find(std::path::Path::new(cwd))
        .ok()
        .filter(|p| p.config.harness == "claude")
        .and_then(|p| p.goal_containing(std::path::Path::new(cwd)))
        .is_some();
    if !in_goal {
        return 0;
    }
    let req = json!({
        "cmd": "hook",
        "harness": "claude",
        "event": v["hook_event_name"],
        "session_id": v["session_id"],
        "cwd": cwd,
        "message": v["message"],
        "notification_type": v["notification_type"],
        "tool_name": v["tool_name"],
        "tool_input": v["tool_input"],
    });
    let _ = crate::client::request_if_running(req, Duration::from_millis(500));
    0
}

fn hook_command() -> Result<String> {
    let exe = std::env::current_exe()?.canonicalize()?;
    Ok(format!(
        "{} hook claude",
        shell_quote(&exe.to_string_lossy())
    ))
}

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Add docket's hook to `~/.claude/settings.json`, after confirming.
pub fn setup(yes: bool) -> Result<()> {
    let path = crate::paths::claude_settings();
    let mut settings: Value = if path.exists() {
        serde_json::from_str(&std::fs::read_to_string(&path)?)
            .with_context(|| format!("reading {}", path.display()))?
    } else {
        json!({})
    };
    let cmd = hook_command()?;
    let hooks = settings
        .as_object_mut()
        .context("settings.json is not an object")?
        .entry("hooks")
        .or_insert(json!({}));
    let mut added = Vec::new();
    for (event, matcher) in EVENTS {
        let list = hooks
            .as_object_mut()
            .context("hooks is not an object")?
            .entry(*event)
            .or_insert(json!([]));
        let arr = list.as_array_mut().context("hook list is not an array")?;
        let present = arr.iter().any(|g| {
            g["hooks"]
                .as_array()
                .map(|hs| {
                    hs.iter().any(|h| {
                        h["command"]
                            .as_str()
                            .map(|c| c.ends_with(" hook claude"))
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false)
        });
        if present {
            continue;
        }
        let mut group = json!({"hooks": [{"type": "command", "command": cmd, "timeout": 5}]});
        if let Some(m) = matcher {
            group["matcher"] = json!(m);
        }
        arr.push(group);
        added.push(match matcher {
            Some(m) => format!("{event} ({m})"),
            None => event.to_string(),
        });
    }
    if added.is_empty() {
        println!(
            "docket's Claude Code hook is already installed in {}.",
            path.display()
        );
        return Ok(());
    }
    println!("docket will add this hook to {}:", path.display());
    println!("  command: {cmd}");
    println!("  events:  {}", added.join(", "));
    println!("It tells dk serve when a Claude Code session in a goal folder waits on you or ends a turn.");
    println!(
        "Outside goal folders, or when dk serve is not running, it exits at once and does nothing."
    );
    if !yes {
        if !std::io::stdin().is_terminal() {
            anyhow::bail!("not a terminal: run `dk setup --yes` to install without asking");
        }
        print!("Install it? [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim(), "y" | "Y" | "yes") {
            println!("Not installed.");
            return Ok(());
        }
    }
    if path.exists() {
        std::fs::copy(&path, path.with_extension("json.docket-backup"))?;
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(&path, serde_json::to_string_pretty(&settings)? + "\n")?;
    println!(
        "Installed. A backup of the previous file is next to it (settings.json.docket-backup)."
    );
    Ok(())
}
