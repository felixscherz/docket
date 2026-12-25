//! Records Cargo's target folder in the binary, so that a development build knows itself
//! (docs/specs/instances.md, "Which instance a `dk` uses"), and the build id that `dk serve` answers `ping` with,
//! so that the app knows a daemon of another build (docs/specs/app.md).

use std::path::{Path, PathBuf};
use std::process::Command;

/// What a build is made of: a change here is another build. Paths in the repository.
const SOURCES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "build.rs",
    "src",
    "docket-web/Cargo.toml",
    "docket-web/src",
    "docket-web/web",
    "docket-app/Cargo.toml",
    "docket-app/Cargo.lock",
    "docket-app/build.rs",
    "docket-app/src",
    "docket-app/web",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // <target>[/<triple>]/<profile>/build/…/out; what is below `build` depends on Cargo's version.
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let build = out
        .ancestors()
        .find(|d| d.file_name().is_some_and(|n| n == "build"));
    let mut target = build
        .and_then(|b| b.ancestors().nth(2))
        .map(PathBuf::from)
        .unwrap_or_default();
    if target.file_name() == std::env::var_os("TARGET").as_deref() {
        target.pop();
    }
    // Not named DOCKET_…: Cargo also sets it for what `cargo run` and `cargo test` start.
    println!("cargo:rustc-env=DK_BUILT_IN={}", target.display());
    println!("cargo:rustc-env=DK_BUILD={}", build_id());
}

fn git(repo: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h = (*h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// `<version>+<commit>`, with `.dirty.<hash of the changes>` when the sources differ from the commit, or only the
/// version outside a git checkout. The same sources give the same id, whichever workspace builds the library.
fn build_id() -> String {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let repo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let sources: Vec<&str> = SOURCES
        .iter()
        .copied()
        .filter(|p| repo.join(p).exists())
        .collect();
    for p in &sources {
        println!("cargo:rerun-if-changed={p}");
    }
    let Some(head) = git(&repo, &["rev-parse", "HEAD"]) else {
        return version;
    };
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).trim().to_string();
    for f in ["HEAD", "index"] {
        if let Some(p) = git(&repo, &["rev-parse", "--git-path", f]) {
            let p = repo.join(text(p));
            if p.exists() {
                println!("cargo:rerun-if-changed={}", p.display());
            }
        }
    }
    let commit: String = text(head).chars().take(12).collect();
    let mut diff = vec!["diff", "HEAD", "--binary", "--"];
    diff.extend(&sources);
    let mut others = vec!["ls-files", "--others", "--exclude-standard", "-z", "--"];
    others.extend(&sources);
    let changes = git(&repo, &diff).unwrap_or_default();
    let untracked = git(&repo, &others).unwrap_or_default();
    if changes.is_empty() && untracked.is_empty() {
        return format!("{version}+{commit}");
    }
    let mut h = 0xcbf2_9ce4_8422_2325;
    fnv(&mut h, &changes);
    for name in untracked.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        fnv(&mut h, name);
        fnv(
            &mut h,
            &std::fs::read(repo.join(String::from_utf8_lossy(name).as_ref())).unwrap_or_default(),
        );
    }
    format!("{version}+{commit}.dirty.{:08x}", h as u32)
}
