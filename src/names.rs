//! Names, session IDs and handles, and who is calling.

use anyhow::{bail, Result};

/// The file with the note for a bot's agent (docs/specs/awareness.md).
pub const NOTE_VAR: &str = "DOCKET_NOTE";

/// Whom what a terminal, setup, hook or handler asks for is for; empty for nobody (docs/specs/identities.md).
pub const FOR_VAR: &str = "DOCKET_FOR";

/// The identity variables a session's processes carry; `dk serve`, handlers and TUIs drop them.
pub const IDENTITY_VARS: &[&str] = &[
    "DOCKET_DIR",
    "DOCKET_KIND",
    "DOCKET_NAME",
    "DOCKET_PROJECT_DIR",
    "DOCKET_HARNESS",
    "DOCKET_SESSION",
    "DOCKET_STARTED_BY",
    FOR_VAR,
    "DOCKET_BOT_ID",
    "DOCKET_PORT_OFFSET",
    "DOCKET_ACP_SESSION_ID",
    NOTE_VAR,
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

/// A typed name made a valid one (docs/specs/onboarding.md): lower-cased, each run of other characters a `-`, none at
/// either end. A URL or a path is not a name, but an argument in the wrong place.
pub fn make_name(kind: &str, s: &str) -> Result<String> {
    if s.contains('/') || s.starts_with('~') || (s.contains('@') && s.contains(':')) {
        bail!("{s:?} is a URL or a path, not a {kind}; the name comes first");
    }
    let n = slug(s);
    if n.is_empty() {
        bail!("no {kind} can be made from {s:?}: it needs a letter from a to z or a digit");
    }
    check_name(kind, &n)?;
    Ok(n)
}

/// Lower-cased, with each run of characters a name does not allow as one `-`, and none at either end.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-') {
            out.push(c);
        } else if !out.ends_with('\u{0}') {
            out.push('\u{0}');
        }
    }
    out.replace('\u{0}', "-").trim_matches('-').to_string()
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

/// Who calls `dk`: `bot:<DOCKET_BOT_ID>`, else `DOCKET_STARTED_BY`, else the person in `DOCKET_FOR`. Empty for the
/// owner of the docket that is asked, whose name only that docket knows.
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
    match std::env::var(FOR_VAR) {
        Ok(p) if !p.is_empty() => format!("user:{p}"),
        _ => String::new(),
    }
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
    fn typed_names_become_valid() {
        for (typed, name) in [
            ("Product Owner", "product-owner"),
            ("po", "po"),
            ("  MyApp! ", "myapp"),
            ("a & b", "a-b"),
            ("Über_x.y", "ber_x.y"),
        ] {
            assert_eq!(make_name("bot name", typed).unwrap(), name);
        }
        for bad in [
            "",
            "!!",
            ".x",
            "a..b",
            "~/bots/po",
            "git@host:a.git",
            "https://h/a",
        ] {
            assert!(make_name("bot name", bad).is_err(), "{bad}");
        }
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
