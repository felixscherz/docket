//! Going back to the project root: `dk path` / `dk path --root` print it, and `dk cd` / `dk cd --root`
//! go there through the shell function from `dk shell-init`.

mod common;
use common::*;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A project with repository `api` and goal `fix-login`; returns the goal's folder.
fn with_goal(env: &Env) -> PathBuf {
    env.repo("api", "main");
    env.dk_ok(&["new", "fix-login", "Fix the login", "--repo", "api"]);
    PathBuf::from(env.dk_ok(&["path", "fix-login"]).trim())
}

/// A folder outside any project.
fn outside(env: &Env) -> PathBuf {
    let d = env.base().join("elsewhere");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn root(env: &Env) -> String {
    env.root.canonicalize().unwrap().display().to_string()
}

#[test]
fn path_without_a_goal_or_with_root_prints_the_project_root_from_anywhere_in_it() {
    let env = Env::new();
    let goal = with_goal(&env);
    let deep = goal.join("api");
    std::fs::create_dir_all(deep.join("src/nested")).unwrap();
    for dir in [
        env.root.clone(),
        goal.clone(),
        deep.clone(),
        deep.join("src/nested"),
    ] {
        for args in [&["path"][..], &["path", "--root"][..]] {
            let out = env.cmd(&dir, args).output().unwrap();
            assert!(
                out.status.success(),
                "{args:?} in {}: {}",
                dir.display(),
                stderr(&out)
            );
            assert_eq!(
                stdout(&out).trim(),
                root(&env),
                "{args:?} in {}",
                dir.display()
            );
        }
    }
    // With a goal it still prints the goal's folder.
    let out = env.cmd(&deep, &["path", "fix-login"]).output().unwrap();
    assert_eq!(stdout(&out).trim(), goal.display().to_string());
}

#[test]
fn cd_without_the_shell_function_prints_the_root_and_names_the_function() {
    let env = Env::new();
    let goal = with_goal(&env);
    for args in [&["cd"][..], &["cd", "--root"][..]] {
        let out = env.cmd(&goal.join("api"), args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        assert_eq!(stdout(&out).trim(), root(&env));
        assert!(stderr(&out).contains("dk shell-init"), "{}", stderr(&out));
    }
}

#[test]
fn root_together_with_a_goal_is_a_usage_error() {
    let env = Env::new();
    let goal = with_goal(&env);
    for args in [
        &["path", "--root", "fix-login"][..],
        &["cd", "--root", "fix-login"][..],
        &["cd", "fix-login", "--root"][..],
    ] {
        let out = env.cmd(&goal, args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", stderr(&out));
        assert!(stdout(&out).is_empty(), "{args:?}: {}", stdout(&out));
        assert!(stderr(&out).contains("--root"), "{}", stderr(&out));
    }
}

#[test]
fn outside_a_project_path_and_cd_fail_with_the_not_in_a_project_error() {
    let env = Env::new();
    let dir = outside(&env);
    for args in [
        &["path"][..],
        &["path", "--root"][..],
        &["cd"][..],
        &["cd", "--root"][..],
    ] {
        let out = env.cmd(&dir, args).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
        assert!(stdout(&out).is_empty(), "{args:?}: {}", stdout(&out));
        assert!(
            stderr(&out).contains("not in a docket project"),
            "{args:?}: {}",
            stderr(&out)
        );
    }
}

/// The shells to check the function in: `sh` and `bash` always, `zsh` when it is installed.
fn shells() -> Vec<&'static str> {
    let mut v = vec!["sh", "bash"];
    if Command::new("zsh").arg("-c").arg("true").output().is_ok() {
        v.push("zsh");
    }
    v
}

/// Runs `script` in `shell`, started in `dir`, after sourcing `dk shell-init <shell>`,
/// with `dk` on PATH resolving to the built binary.
fn in_shell(env: &Env, shell: &str, dir: &Path, script: &str) -> Output {
    let bin = env.base().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let link = bin.join("dk");
    if !link.exists() {
        std::os::unix::fs::symlink(dk_bin(), &link).unwrap();
    }
    let init_name = if shell == "sh" { "bash" } else { shell };
    let init = env.base().join(format!("init.{shell}"));
    let out = env.cmd(dir, &["shell-init", init_name]).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    std::fs::write(&init, &out.stdout).unwrap();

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
        .arg(format!(". '{}'\n{script}", init.display()))
        .output()
        .unwrap()
}

#[test]
fn the_shell_function_goes_to_the_root_from_a_goal_and_still_goes_to_goals() {
    let env = Env::new();
    let goal = with_goal(&env);
    let wt = goal.join("api");
    for shell in shells() {
        let out = in_shell(&env, shell, &wt, "dk cd && pwd -P");
        assert!(out.status.success(), "{shell}: {}", stderr(&out));
        assert_eq!(stdout(&out).trim(), root(&env), "{shell}");
        assert!(stderr(&out).is_empty(), "{shell}: {}", stderr(&out));

        let out = in_shell(&env, shell, &wt, "dk cd --root && pwd -P");
        assert!(out.status.success(), "{shell}: {}", stderr(&out));
        assert_eq!(stdout(&out).trim(), root(&env), "{shell}");

        let out = in_shell(&env, shell, &env.root, "dk cd fix-login && pwd -P");
        assert!(out.status.success(), "{shell}: {}", stderr(&out));
        assert_eq!(stdout(&out).trim(), goal.display().to_string(), "{shell}");

        // Other commands pass through to `dk`.
        let out = in_shell(&env, shell, &wt, "dk path fix-login; pwd -P");
        assert!(out.status.success(), "{shell}: {}", stderr(&out));
        assert_eq!(
            stdout(&out).trim(),
            format!("{}\n{}", goal.display(), wt.display()),
            "{shell}"
        );

        // `dk cd --help` prints the help and stays.
        let out = in_shell(&env, shell, &wt, "dk cd --help; pwd -P");
        assert!(stdout(&out).contains("--root"), "{shell}: {}", stdout(&out));
        assert!(
            stdout(&out).trim_end().ends_with(&wt.display().to_string()),
            "{shell}: {}",
            stdout(&out)
        );
    }
}

#[test]
fn the_shell_function_stays_put_when_dk_cd_fails() {
    let env = Env::new();
    let goal = with_goal(&env);
    let wt = goal.join("api");
    let elsewhere = outside(&env);
    for shell in shells() {
        for (dir, cmd, needle) in [
            (&wt, "dk cd --root fix-login", "--root"),
            (&wt, "dk cd no-such-goal", "no-such-goal"),
            (&elsewhere, "dk cd", "not in a docket project"),
            (&elsewhere, "dk cd --root", "not in a docket project"),
        ] {
            let out = in_shell(&env, shell, dir, &format!("{cmd}; s=$?; pwd -P; exit $s"));
            assert!(!out.status.success(), "{shell} {cmd}");
            assert_eq!(
                stdout(&out).trim(),
                dir.display().to_string(),
                "{shell} {cmd}"
            );
            assert!(
                stderr(&out).contains(needle),
                "{shell} {cmd}: {}",
                stderr(&out)
            );
        }
    }
}
