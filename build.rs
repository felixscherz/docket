//! Records Cargo's target folder in the binary, so that a development build knows itself
//! (docs/specs/instances.md, "Which instance a `dk` uses").

use std::path::PathBuf;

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
}
