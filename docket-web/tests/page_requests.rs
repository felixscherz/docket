//! Every request the page sends names an operation the core defines (src/protocol.rs). Their fields are checked
//! where the page sends them, by the Playwright tests in e2e/: dk serve refuses a field an operation does not have.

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
