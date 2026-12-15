//! Builds the web UI (`web/`) so `src/web.rs` can embed `web/dist` in the binary.
//! Needs Node and npm. `DOCKET_SKIP_WEB_BUILD=1` skips it (a placeholder page is embedded).

use std::path::Path;
use std::process::Command;

fn main() {
    for p in [
        "web/src",
        "web/index.html",
        "web/package.json",
        "web/package-lock.json",
        "web/vite.config.ts",
        "web/tsconfig.json",
    ] {
        println!("cargo:rerun-if-changed={p}");
    }
    println!("cargo:rerun-if-env-changed=DOCKET_SKIP_WEB_BUILD");
    let web = Path::new("web");
    let dist = web.join("dist");
    if std::env::var_os("DOCKET_SKIP_WEB_BUILD").is_some() {
        if !dist.join("index.html").exists() {
            std::fs::create_dir_all(&dist).unwrap();
            std::fs::write(
                dist.join("index.html"),
                "<!doctype html><title>docket</title><p>Built without the web UI (DOCKET_SKIP_WEB_BUILD).</p>",
            )
            .unwrap();
        }
        return;
    }
    if !web.join("node_modules").exists() {
        npm(&["ci"]);
    }
    npm(&["run", "build"]);
}

fn npm(args: &[&str]) {
    let out = Command::new("npm")
        .args(args)
        .current_dir("web")
        .output()
        .unwrap_or_else(|e| {
            panic!("building the web UI needs npm (Node), which was not found: {e}; set DOCKET_SKIP_WEB_BUILD=1 to build without it")
        });
    if !out.status.success() {
        panic!(
            "`npm {}` in web/ failed:\n{}\n{}",
            args.join(" "),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
