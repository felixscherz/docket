//! Tab completion: `dk` lists goal slugs and repository names when the shell asks through
//! `DOCKET_COMPLETE`, and `dk shell-init zsh|bash` registers it.

mod common;
use common::*;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A project with repositories `api` and `web`, goals `fix-login` and `fix-logout` on `api`,
/// and goal `add-search`, closed with `dk done` so it is archived.
fn project(env: &Env) {
    env.repo("api", "main");
    env.repo("web", "main");
    env.dk_ok(&["new", "fix-login", "Fix the login", "--repo", "api"]);
    env.dk_ok(&["new", "fix-logout", "Fix the logout", "--repo", "api"]);
    env.dk_ok(&["new", "add-search", "Add search", "--repo", "web"]);
    env.dk_ok(&["done", "add-search", "--force"]);
}

/// The values `dk` offers for the last of `words` (the word being completed), asked as zsh asks, in `dir`;
/// flags, which clap offers too, are left out.
fn complete_in(env: &Env, dir: &Path, words: &[&str]) -> (Vec<String>, Output) {
    let mut args = vec!["--", "dk"];
    args.extend_from_slice(words);
    let out = env
        .cmd(dir, &args)
        .env("DOCKET_COMPLETE", "zsh")
        .env("_CLAP_IFS", "\n")
        .env("_CLAP_COMPLETE_INDEX", words.len().to_string())
        .output()
        .unwrap();
    let values = stdout(&out)
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| l.split(':').next().unwrap().to_string())
        .filter(|v| !v.starts_with('-'))
        .collect();
    (values, out)
}

fn complete(env: &Env, words: &[&str]) -> Vec<String> {
    let (values, out) = complete_in(env, &env.root, words);
    assert!(out.status.success(), "{words:?}: {}", stderr(&out));
    values
}

#[test]
fn goal_arguments_complete_the_active_goals_slugs() {
    let env = Env::new();
    project(&env);
    for cmd in ["cd", "path", "edit", "run", "add", "done", "show"] {
        assert_eq!(
            complete(&env, &[cmd, ""]),
            ["fix-login", "fix-logout"],
            "dk {cmd}"
        );
        assert_eq!(
            complete(&env, &[cmd, "fix-logo"]),
            ["fix-logout"],
            "dk {cmd}"
        );
        assert!(
            complete(&env, &[cmd, "add"]).is_empty(),
            "dk {cmd}: archived goal"
        );
    }
}

#[test]
fn goal_names_complete_from_anywhere_in_the_project() {
    let env = Env::new();
    project(&env);
    let wt = PathBuf::from(env.dk_ok(&["path", "fix-login"]).trim()).join("api");
    let (values, out) = complete_in(&env, &wt, &["cd", "fix"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(values, ["fix-login", "fix-logout"]);
}

#[test]
fn repository_arguments_complete_the_projects_repositories() {
    let env = Env::new();
    project(&env);
    assert_eq!(
        complete(&env, &["new", "x", "text", "--repo", ""]),
        ["api", "web"]
    );
    assert_eq!(
        complete(&env, &["new", "x", "text", "--repo", "w"]),
        ["web"]
    );
    assert_eq!(complete(&env, &["add", "fix-login", ""]), ["api", "web"]);
    assert_eq!(complete(&env, &["add", "fix-login", "web", "a"]), ["api"]);
}

#[test]
fn subcommands_complete() {
    let env = Env::new();
    project(&env);
    assert_eq!(complete(&env, &["do"]), ["done"]);
}

#[test]
fn outside_a_project_nothing_is_offered_and_nothing_printed() {
    let env = Env::new();
    let elsewhere = env.base().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    for words in [
        &["cd", ""][..],
        &["add", "x", ""][..],
        &["new", "x", "t", "--repo", ""][..],
    ] {
        let (values, out) = complete_in(&env, &elsewhere, words);
        assert!(out.status.success(), "{words:?}: {}", stderr(&out));
        assert!(values.is_empty(), "{words:?}: {values:?}");
        assert!(stderr(&out).is_empty(), "{words:?}: {}", stderr(&out));
    }
}

/// Runs `script` in `shell` in `dir` with `dk` on PATH resolving to the built binary.
fn shell(env: &Env, shell: &str, dir: &Path, script: &str) -> Output {
    let bin = env.base().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let link = bin.join("dk");
    if !link.exists() {
        std::os::unix::fs::symlink(dk_bin(), &link).unwrap();
    }
    let template = env.cmd(dir, &[]);
    let mut c = Command::new(shell);
    for (k, v) in template.get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    c.env("PATH", path)
        .current_dir(dir)
        .arg("-c")
        .arg(script)
        .output()
        .unwrap()
}

fn have(shell: &str) -> bool {
    Command::new(shell).arg("-c").arg("true").output().is_ok()
}

#[test]
fn bash_completes_goal_names_through_shell_init() {
    let env = Env::new();
    project(&env);
    let script = r#"
eval "$(dk shell-init bash)" || exit 1
COMP_WORDS=(dk cd fix-logi); COMP_CWORD=2; COMP_TYPE=9
_clap_complete_dk dk fix-logi dk
printf '%s\n' "${COMPREPLY[@]}"
"#;
    let out = shell(&env, "bash", &env.root, script);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "fix-login");
}

#[test]
fn zsh_registers_completion_after_compinit_and_still_loads_without_it() {
    let env = Env::new();
    if !have("zsh") {
        return;
    }
    let home = env.base().join("zsh-home");
    std::fs::create_dir_all(&home).unwrap();
    let with = format!(
        "autoload -Uz compinit && compinit -u -d '{}/.zcompdump' && eval \"$(dk shell-init zsh)\" && print -r -- $_comps[dk]",
        home.display()
    );
    let out = shell(&env, "zsh", &env.root, &with);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "_clap_dynamic_completer_dk");

    let out = shell(
        &env,
        "zsh",
        &env.root,
        "eval \"$(dk shell-init zsh)\" && dk path --root",
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).is_empty(), "{}", stderr(&out));
}

#[test]
fn sh_gets_only_the_shell_function() {
    let env = Env::new();
    let out = env.dk(&["shell-init", "sh"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("dk()"), "{text}");
    assert!(
        !text.contains("complete") && !text.contains("compdef"),
        "{text}"
    );
}
