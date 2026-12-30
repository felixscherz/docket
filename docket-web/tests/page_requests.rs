//! Every request the page sends names an operation the core defines (src/protocol.rs). Their fields are checked
//! where the page sends them, by the Playwright tests in e2e/: dk serve refuses a field an operation does not have.
//! And whatever the page can do, `dk` can (AGENTS.md, guardrail 7).

use docket::protocol::{AttachMsg, Request};
use serde_json::json;

/// The names after `op: '` in the page's code.
fn ops_in_page() -> Vec<String> {
    let page = include_str!("../web/app.js");
    let mut out: Vec<String> = page
        .split("op: '")
        .skip(1)
        .map(|rest| rest.split('\'').next().unwrap().to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[test]
fn the_page_sends_only_operations_the_core_defines() {
    let ops = ops_in_page();
    assert!(ops.iter().any(|o| o == "session_new"), "found {ops:?}");
    for op in ops {
        // Messages on an attached session's stream are not requests.
        if serde_json::from_value::<AttachMsg>(json!({"op": op})).is_ok()
            || matches!(op.as_str(), "prompt" | "answer")
        {
            continue;
        }
        let e = Request::parse(json!({"op": op}))
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(
            !e.starts_with("unknown request"),
            "the page sends {op}, which dk serve does not know"
        );
    }
}

/// Operations of the page without a `dk` command. Adding one here needs my approval.
const ONLY_IN_PAGE: &[&str] = &[
    // The page's own check that `dk serve` answers.
    "ping",
    // Typing into a terminal: `dk term attach` is an open question (docs/open-questions.md, 9).
    "term_attach",
];

#[test]
fn whatever_the_page_does_dk_can_do() {
    // What `dk` sends: its commands, and `dk acp`.
    let dk = [
        include_str!("../../src/cli.rs"),
        include_str!("../../src/acp_agent.rs"),
    ]
    .concat();
    for op in ops_in_page() {
        if matches!(op.as_str(), "prompt" | "answer" | "cancel") {
            continue; // Messages on an attached session's stream, not requests.
        }
        let variant: String = op
            .split('_')
            .map(|w| w[..1].to_uppercase() + &w[1..])
            .collect();
        let sent = dk
            .split(&format!("Request::{variant}"))
            .skip(1)
            .any(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()));
        let only_page = ONLY_IN_PAGE.contains(&op.as_str());
        assert!(
            sent || only_page,
            "the page sends {op}, but no dk command does: add the command first"
        );
        assert!(
            !(sent && only_page),
            "dk sends {op} now: take it off ONLY_IN_PAGE"
        );
    }
}
