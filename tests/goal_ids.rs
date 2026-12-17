//! Goal IDs: each goal can be named by a prefix of an ID derived from its slug, as `dk ls` shows it.

mod common;
use common::*;
use docket::project::goal_id;

fn new_goal(env: &Env, slug: &str) -> String {
    env.dk_ok(&["new", slug, "Something", "--repo", "api"])
}

/// Two slugs, besides `avoid`, whose IDs share their first four characters.
fn twins() -> (String, String) {
    let mut seen = std::collections::HashMap::new();
    for i in 0.. {
        let slug = format!("t{i}");
        if let Some(other) = seen.insert(goal_id(&slug)[..4].to_string(), slug.clone()) {
            return (other, slug);
        }
    }
    unreachable!()
}

fn path_of(env: &Env, goal: &str) -> String {
    env.dk_ok(&["path", goal]).trim().to_string()
}

#[test]
fn ls_shows_each_goals_handle_and_every_goal_command_takes_it() {
    let env = Env::new();
    env.repo("api", "main");
    let id = goal_id("fix-login");
    let handle = &id[..4];
    let out = new_goal(&env, "fix-login");
    assert!(
        out.contains(&format!("Created goal fix-login ({handle})")),
        "{out}"
    );

    let ls = env.dk_ok(&["ls"]);
    let mut lines = ls.lines();
    assert!(lines.next().unwrap().starts_with("ID  "), "{ls}");
    assert!(
        lines
            .next()
            .unwrap()
            .starts_with(&format!("{handle}  fix-login")),
        "{ls}"
    );
    let g = &env.ls_json()[0];
    assert_eq!(g["id"], id.as_str());
    assert_eq!(g["handle"], handle);

    let dir = env.root.join("goals/fix-login");
    assert_eq!(path_of(&env, handle), dir.to_str().unwrap());
    // The whole ID, a longer prefix, and upper case work too.
    assert_eq!(path_of(&env, &id), dir.to_str().unwrap());
    assert_eq!(
        path_of(&env, &id[..7].to_uppercase()),
        dir.to_str().unwrap()
    );
    let cd = env.dk(&["cd", handle]);
    assert_eq!(stdout(&cd).trim(), dir.to_str().unwrap());

    let edit = env
        .cmd(&env.root, &["edit", handle])
        .env("VISUAL", "echo")
        .output()
        .unwrap();
    assert!(edit.status.success(), "{}", stderr(&edit));
    assert_eq!(stdout(&edit).trim(), dir.to_str().unwrap());

    let show = env.show_json(handle);
    assert_eq!(show["goal"]["slug"], "fix-login");

    let run = env.dk_ok(&["run", handle, "hi"]);
    assert!(run.contains("for fix-login"), "{run}");
    let h = run
        .split("Started session ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    env.wait_activity("fix-login", &h, &["unread"], 20);

    let done = env.dk_ok(&["done", handle]);
    assert!(done.contains("Closed fix-login"), "{done}");
    assert!(!dir.exists());
}

#[test]
fn an_exact_slug_wins_over_another_goals_id() {
    let env = Env::new();
    env.repo("api", "main");
    new_goal(&env, "fix-login");
    let handle = goal_id("fix-login")[..4].to_string();
    new_goal(&env, &handle);
    assert_eq!(
        path_of(&env, &handle),
        env.root.join("goals").join(&handle).to_str().unwrap()
    );
    // The longer prefix still reaches fix-login.
    assert_eq!(
        path_of(&env, &goal_id("fix-login")[..6]),
        env.root.join("goals/fix-login").to_str().unwrap()
    );
}

#[test]
fn a_prefix_two_goals_share_is_refused_and_their_handles_grow() {
    let env = Env::new();
    env.repo("api", "main");
    let (a, b) = twins();
    new_goal(&env, &a);
    new_goal(&env, &b);
    let shared = &goal_id(&a)[..4];
    let out = env.dk(&["path", shared]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("matches goals") && err.contains(&a) && err.contains(&b),
        "{err}"
    );
    // Nothing ran: dk done refuses the same way and leaves both goals.
    assert_eq!(env.dk(&["done", shared, "--force"]).status.code(), Some(1));
    assert!(env.root.join("goals").join(&a).exists() && env.root.join("goals").join(&b).exists());

    for g in env.ls_json() {
        let h = g["handle"].as_str().unwrap();
        assert!(h.len() > 4, "{g}");
        let slug = g["slug"].as_str().unwrap();
        assert_eq!(
            path_of(&env, h),
            env.root.join("goals").join(slug).to_str().unwrap()
        );
    }
}

#[test]
fn a_prefix_shorter_than_four_characters_is_refused() {
    let env = Env::new();
    env.repo("api", "main");
    new_goal(&env, "fix-login");
    let out = env.dk(&["path", &goal_id("fix-login")[..3]]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("at least 4 characters"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn show_refuses_a_prefix_that_names_a_goal_and_a_session() {
    let env = Env::new();
    env.repo("api", "main");
    new_goal(&env, "G");
    let id = goal_id("G");
    // A Claude Code TUI in the goal folder whose session ID starts like the goal's ID.
    let session = format!("{}-aaaa", &id[..8]);
    env.set_claude_agents(&format!(
        r#"[{{"pid": {}, "cwd": "{}", "kind": "interactive", "startedAt": 1, "sessionId": "{session}", "name": "x", "status": "idle"}}]"#,
        std::process::id(),
        env.root.join("goals/G").display(),
    ));
    env.wait_activity("G", &id[..8], &["idle", "unread"], 10);
    let out = env.dk(&["show", &id[..4]]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("names goal") && err.contains("session"),
        "{err}"
    );
    // The exact slug is still the goal.
    assert_eq!(env.show_json("G")["goal"]["slug"], "G");
}
