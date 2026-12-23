//! Records Cargo's target folder in the binary, so that a development build knows itself
//! (docs/specs/instances.md, "Which instance a `dk` uses").

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // <target>[/<triple>]/<profile>/build/<package>-<hash>/out
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mut target = out
        .ancestors()
        .nth(4)
        .map(PathBuf::from)
        .unwrap_or_default();
    if target.file_name() == std::env::var_os("TARGET").as_deref() {
        target.pop();
    }
    println!("cargo:rustc-env=DOCKET_TARGET_FOLDER={}", target.display());
}
