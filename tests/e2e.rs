//! End-to-end against the real, pinned ACP adapters. They spend tokens, so they only run on demand:
//!
//!     cargo test --test e2e -- --ignored
//!
//! Each test removes the sessions it created from the harness's store.

mod common;
use common::*;
use std::path::Path;

fn real_env() -> Env {
    let env = Env::new();
    // Use the real adapters, not the fake agent.
    std::fs::write(env.base().join("cfg/config.toml"), "").unwrap();
    env.repo("api", "main");
    env.dk_ok(&["new", "E2E", "Smoke test", "--repo", "api"]);
    env
}

fn run(env: &Env, args: &[&str]) -> String {
    let out = env.dk_ok(args);
    out.split("Started session ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string()
}

fn forget_claude(goal_dir: &Path) {
    let name: String = goal_dir
        .to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let home = std::env::var("HOME").unwrap();
    let _ = std::fs::remove_dir_all(Path::new(&home).join(".claude/projects").join(name));
}

#[test]
#[ignore]
fn claude_code_through_its_acp_adapter() {
    let env = real_env();
    let goal_dir = env.root.join("goals/E2E");
    let h = run(
        &env,
        &["run", "E2E", "Reply with just the word PONG.", "--claude"],
    );
    let s = env.wait_activity("E2E", &h, &["unread", "error"], 180);
    forget_claude(&goal_dir);
    assert_eq!(s["activity"], "unread", "{s}");
    assert!(s["last_message"].as_str().unwrap().contains("PONG"), "{s}");
}

#[test]
#[ignore]
fn opencode_through_opencode_acp() {
    let env = real_env();
    let h = run(
        &env,
        &["run", "E2E", "Reply with just the word PING.", "--opencode"],
    );
    let s = env.wait_activity("E2E", &h, &["unread", "error"], 180);
    let id = s["id"].as_str().unwrap().to_string();
    let _ = std::process::Command::new("opencode")
        .args(["session", "delete", &id])
        .current_dir(env.root.join("goals/E2E"))
        .output();
    assert_eq!(s["activity"], "unread", "{s}");
    assert!(s["last_message"].as_str().unwrap().contains("PING"), "{s}");
}
