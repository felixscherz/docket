//! `dk debug paths`: where docket's files are, read locally without dk serve.

mod common;
use common::Env;

#[test]
fn debug_paths_prints_the_user_configuration_without_dk_serve() {
    let mut e = Env::new();
    let expected = format!("config  {}\n", e.config_path().display());

    // dk serve is not running, and the file exists.
    let out = e.dk(&["debug", "paths"]);
    out.ok();
    assert_eq!(out.stdout, expected);
    assert!(!e.root().join("state/dk.sock").exists());

    // The file does not exist.
    std::fs::remove_file(e.config_path()).unwrap();
    let out = e.dk(&["debug", "paths"]);
    out.ok();
    assert_eq!(out.stdout, expected);
    assert!(!e.config_path().exists());

    // dk serve is running.
    e.write_config("bots = []\nprojects = []\n");
    e.start_serve();
    let out = e.dk(&["debug", "paths"]);
    out.ok();
    assert_eq!(out.stdout, expected);
}

#[test]
fn debug_paths_follows_docket_config_dir() {
    let e = Env::new();
    let other = e.root().join("elsewhere");
    let out = e.dk_env(
        &e.root(),
        &[("DOCKET_CONFIG_DIR", other.to_str().unwrap())],
        &["debug", "paths"],
    );
    out.ok();
    assert_eq!(
        out.stdout,
        format!("config  {}\n", other.join("config.toml").display())
    );
}
