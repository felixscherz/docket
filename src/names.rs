//! Names, session IDs and handles, and who is calling.

use anyhow::{bail, Result};

/// The identity variables a session's processes carry; `dk serve`, handlers and TUIs drop them.
pub const IDENTITY_VARS: &[&str] = &[
    "DOCKET_DIR",
    "DOCKET_KIND",
    "DOCKET_NAME",
    "DOCKET_PROJECT_DIR",
    "DOCKET_HARNESS",
    "DOCKET_SESSION",
    "DOCKET_STARTED_BY",
    "DOCKET_BOT_ID",
    "DOCKET_PORT_OFFSET",
    "DOCKET_ACP_SESSION_ID",
];

/// A bot name or workspace slug: `[a-z0-9][a-z0-9._-]{0,63}`, and a valid git branch name.
pub fn check_name(kind: &str, s: &str) -> Result<()> {
    let ok_chars = s
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    let first_ok = s
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let git_ok = !s.contains("..") && !s.ends_with(".lock") && !s.ends_with('.');
    if s.is_empty() || s.len() > 64 || !ok_chars || !first_ok || !git_ok {
        bail!("invalid {kind} {s:?}: use [a-z0-9][a-z0-9._-]{{0,63}}, a valid git branch name");
    }
    Ok(())
}

/// A new docket session ID: 12 lowercase hex characters.
pub fn new_id() -> String {
    use std::io::Read;
    let mut buf = [0u8; 6];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    } else {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        buf.copy_from_slice(&n.to_le_bytes()[..6]);
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// The shortest prefix of at least 4 characters that no other ID starts with.
pub fn handle(id: &str, all: &[String]) -> String {
    for len in 4..=id.len() {
        let p = &id[..len];
        if !all.iter().any(|o| o != id && o.starts_with(p)) {
            return p.to_string();
        }
    }
    id.to_string()
}

/// Who calls `dk`: `bot:<DOCKET_BOT_ID>`, else `DOCKET_STARTED_BY`, else `me`.
pub fn caller() -> String {
    if let Ok(b) = std::env::var("DOCKET_BOT_ID") {
        if !b.is_empty() {
            return format!("bot:{b}");
        }
    }
    if let Ok(s) = std::env::var("DOCKET_STARTED_BY") {
        if !s.is_empty() {
            return s;
        }
    }
    "me".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(check_name("slug", "acme-7042").is_ok());
        assert!(check_name("slug", "a.b_c").is_ok());
        assert!(check_name("slug", "ACME").is_err());
        assert!(check_name("slug", "-x").is_err());
        assert!(check_name("slug", "a..b").is_err());
        assert!(check_name("slug", "x.lock").is_err());
        assert!(check_name("slug", &"a".repeat(65)).is_err());
    }

    #[test]
    fn handles() {
        let all = vec!["abcd12345678".to_string(), "abce00000000".to_string()];
        assert_eq!(handle("abcd12345678", &all), "abcd");
        let all = vec!["abcd12345678".to_string(), "abcd10000000".to_string()];
        assert_eq!(handle("abcd12345678", &all), "abcd12");
        assert_eq!(new_id().len(), 12);
    }
}
