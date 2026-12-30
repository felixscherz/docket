//! The guardrails in AGENTS.md that a test can check. The history of the documents is checked by
//! scripts/check-docs.sh, and that `dk` can do what the page can by docket-web/tests/page_requests.rs.

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The files in a folder with one of these extensions, without its subfolders.
fn files(dir: &str, extensions: &[&str]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(root().join(dir))
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .map(|f| f.unwrap().path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| extensions.contains(&e))
        })
        .collect();
    out.sort();
    assert!(!out.is_empty(), "no files in {dir}");
    out
}

/// Guardrail 5: a harness is a name for a launcher, and only the built-in launchers name any.
#[test]
fn only_the_launchers_name_a_harness() {
    let mut found = Vec::new();
    for dir in [
        "src",
        "src/bin",
        "docket-web/src",
        "docket-web/web",
        "docket-app/src",
    ] {
        for file in files(dir, &["rs", "js"]) {
            if file.ends_with("src/config.rs") {
                continue;
            }
            for (n, line) in read(&file).lines().enumerate() {
                let code = line.trim_start();
                if !code.starts_with("//")
                    && docket::config::BUILTIN_HARNESSES
                        .iter()
                        .any(|h| code.contains(h))
                {
                    found.push(format!("{}:{}: {code}", file.display(), n + 1));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "code outside src/config.rs that knows a harness:\n{}",
        found.join("\n")
    );
}

/// The value of a line `<key>: <value>` near the top of a spec.
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .take(12)
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(": "))
}

/// Specs from before the guardrails have no "Fit with the vision".
const GUARDRAILS_FROM: &str = "2026-12-30";

#[test]
fn every_spec_has_a_status_is_listed_and_fits_the_vision() {
    let agents = read(&root().join("AGENTS.md"));
    let mut wrong = Vec::new();
    for file in files("docs/specs", &["md"]) {
        let name = file.file_name().unwrap().to_str().unwrap();
        let text = read(&file);
        let status = field(&text, "Status").unwrap_or_default();
        if !["Draft", "Accepted", "Implemented"]
            .iter()
            .any(|s| status.starts_with(s))
        {
            wrong.push(format!("{name}: its Status is {status:?}"));
        }
        if !agents.contains(&format!("(docs/specs/{name})")) {
            wrong.push(format!(
                "{name}: AGENTS.md does not list it under \"Read before working\""
            ));
        }
        let date = field(&text, "Date").and_then(|d| d.get(..10));
        match date {
            None => wrong.push(format!("{name}: it has no Date")),
            Some(d) if d < GUARDRAILS_FROM => {}
            Some(_) if text.contains("\n## Fit with the vision") => {}
            Some(_) => wrong.push(format!("{name}: it has no section \"Fit with the vision\"")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Links between the documents lead somewhere.
#[test]
fn links_in_the_documents_resolve() {
    let mut broken = Vec::new();
    for dir in [".", "docs", "docs/specs", "docs/research", "docs/spikes"] {
        for file in files(dir, &["md"]) {
            for rest in read(&file).split("](").skip(1) {
                let target = rest.split([')', '#', ' ']).next().unwrap();
                if target.is_empty() || target.contains(':') {
                    continue;
                }
                if !file.parent().unwrap().join(target).exists() {
                    broken.push(format!("{}: {target}", file.display()));
                }
            }
        }
    }
    assert!(broken.is_empty(), "broken links:\n{}", broken.join("\n"));
}
