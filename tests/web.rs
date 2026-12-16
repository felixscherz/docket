//! The web UI's HTTP side: access rules, progress, stale replies, read marks, live changes,
//! and creating and finishing goals (docs/specs/docket.md, Web UI).

mod common;
use common::*;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

struct Web {
    port: u16,
    token: String,
}

struct Resp {
    status: u16,
    headers: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not JSON: {}", self.body))
    }
}

/// Start dk serve (through `dk ls`) and read where its web UI listens.
fn web(env: &Env) -> Web {
    env.dk_ok(&["ls"]);
    let file = env.base().join("st/web.json");
    assert!(wait_for(5, || file.exists()), "no web.json");
    let info: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let url = info["url"].as_str().unwrap();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    Web {
        port: info["port"].as_u64().unwrap() as u16,
        token: std::fs::read_to_string(env.base().join("st/web-token"))
            .unwrap()
            .trim()
            .to_string(),
    }
}

impl Web {
    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    fn raw(&self, method: &str, path: &str, headers: &[(&str, String)], body: &str) -> Resp {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let mut req = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
            req.push_str(&format!("Host: {}\r\n", self.host()));
        }
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        if !body.is_empty() {
            req.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        req.push_str("\r\n");
        req.push_str(body);
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        Resp {
            status,
            headers: head.to_string(),
            body: dechunk(head, body),
        }
    }

    fn cookie(&self) -> (&'static str, String) {
        ("Cookie", format!("dk_token={}", self.token))
    }

    /// A request as the page makes it: with the cookie and a same-origin Origin.
    fn api(&self, env: &Env, req: Value) -> Value {
        let mut req = req;
        req["project"] = json!(env.root);
        let r = self.raw(
            "POST",
            "/api/request",
            &[self.cookie(), ("Origin", format!("http://{}", self.host()))],
            &req.to_string(),
        );
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }

    fn ok(&self, env: &Env, req: Value) -> Value {
        let r = self.api(env, req.clone());
        assert_eq!(r["ok"], true, "{req} -> {r}");
        r["data"].clone()
    }

    fn session(&self, env: &Env, slug: &str, id: &str) -> Value {
        let g = self.ok(
            env,
            json!({"cmd": "show", "target": slug, "mark_seen": false}),
        );
        g["goal"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"].as_str().unwrap().starts_with(id))
            .cloned()
            .unwrap_or(Value::Null)
    }
}

fn dechunk(head: &str, body: &str) -> String {
    if !head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        return body.to_string();
    }
    let mut out = String::new();
    let mut rest = body;
    while let Some((size, after)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 {
            break;
        }
        out.push_str(&after[..n]);
        rest = &after[n + 2..];
    }
    out
}

fn goal(env: &Env) {
    env.repo("api", "main");
    env.dk_ok(&["new", "G", "Retry uploads", "--repo", "api"]);
}

fn run(env: &Env, prompt: &str) -> String {
    let out = env.dk_ok(&["run", "G", prompt]);
    out.split("Started session ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn the_web_ui_is_reached_only_with_the_token_from_this_host() {
    let env = Env::new();
    let w = web(&env);

    // The token is readable only by me.
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(env.base().join("st/web-token"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    // The page itself is served; the API needs the cookie.
    let page = w.raw("GET", "/", &[], "");
    assert_eq!(page.status, 200);
    assert!(
        page.body.contains("<div id=\"root\">") || page.body.contains("docket"),
        "{}",
        page.body
    );
    let r = w.raw("POST", "/api/request", &[], r#"{"cmd":"projects"}"#);
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(w.raw("GET", "/api/events", &[], "").status, 401);

    // A wrong token logs nobody in; the right one sets a strict, HTTP-only cookie.
    let bad = w.raw("GET", "/login?token=nope", &[], "");
    assert_eq!(bad.status, 401);
    assert!(!bad.headers.to_ascii_lowercase().contains("set-cookie"));
    let good = w.raw("GET", &format!("/login?token={}", w.token), &[], "");
    assert!(
        good.status == 303 || good.status == 302 || good.status == 307,
        "{}",
        good.status
    );
    let h = good.headers.to_ascii_lowercase();
    assert!(h.contains("set-cookie: dk_token="), "{h}");
    assert!(
        h.contains("httponly") && h.contains("samesite=strict"),
        "{h}"
    );

    // `next` goes to a page of this site only.
    let to = |next: &str| {
        let r = w.raw(
            "GET",
            &format!("/login?token={}&next={next}", w.token),
            &[],
            "",
        );
        r.headers
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("location:"))
            .map(|l| l[9..].trim().to_string())
            .unwrap_or_default()
    };
    assert_eq!(to("/%23/p/G"), "/#/p/G");
    assert_eq!(to("//evil.example"), "/");
    assert_eq!(to("https://evil.example"), "/");

    let r = w.raw(
        "POST",
        "/api/request",
        &[w.cookie()],
        r#"{"cmd":"projects"}"#,
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["data"]["projects"][0]["root"], json!(env.root));

    // Another Host (DNS rebinding) is refused, even with the cookie.
    let r = w.raw(
        "POST",
        "/api/request",
        &[w.cookie(), ("Host", "evil.example:80".into())],
        r#"{"cmd":"projects"}"#,
    );
    assert_eq!(r.status, 403);
    assert_eq!(
        w.raw("GET", "/", &[("Host", "evil.example".into())], "")
            .status,
        403
    );
    // A state-changing request from another site is refused; from the page it is not.
    let r = w.raw(
        "POST",
        "/api/request",
        &[w.cookie(), ("Origin", "http://evil.example".into())],
        r#"{"cmd":"projects"}"#,
    );
    assert_eq!(r.status, 403);
    let r = w.raw(
        "POST",
        "/api/request",
        &[
            w.cookie(),
            ("Origin", format!("http://localhost:{}", w.port)),
        ],
        r#"{"cmd":"projects"}"#,
    );
    assert_eq!(r.status, 200);
    // Requests outside the web UI's list are refused.
    let r = w.raw("POST", "/api/request", &[w.cookie()], r#"{"cmd":"stop"}"#);
    assert_eq!(r.status, 400);
    assert!(
        env.server_pid().is_some(),
        "dk serve was stopped through the web UI"
    );
}

#[test]
fn a_hosted_turn_shows_its_progress_while_it_runs() {
    let env = Env::new();
    goal(&env);
    let w = web(&env);
    let h = run(&env, "sleep 4");
    let deadline = Instant::now() + Duration::from_secs(10);
    let s = loop {
        let s = w.session(&env, "G", &h);
        if s["progress"]
            .as_array()
            .map(|p| p.len() >= 2)
            .unwrap_or(false)
        {
            break s;
        }
        assert!(Instant::now() < deadline, "no progress: {s:#}");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(s["activity"], "working");
    assert_eq!(
        s["progress"][0],
        json!({"kind": "text", "text": "I will sleep on it."})
    );
    assert_eq!(s["progress"][1]["kind"], "tool");
    assert_eq!(s["progress"][1]["title"], "Sleep 4 seconds");
    assert_eq!(s["progress"][1]["status"], "in_progress");

    let done = env.wait_activity("G", &h, &["unread"], 15);
    assert_eq!(done["last_message"], "slept 4");
    let s = w.session(&env, "G", &h);
    assert_eq!(s["progress"][1]["status"], "completed", "{s:#}");
    assert_eq!(s["progress"][2], json!({"kind": "text", "text": "slept 4"}));
}

#[test]
fn a_reply_to_a_request_that_changed_is_refused_and_nothing_is_sent() {
    let env = Env::new();
    goal(&env);
    let w = web(&env);
    let h = run(&env, "question");
    let s = env.wait_activity("G", &h, &["waiting"], 10);
    let key = format!(
        "{}:{}",
        s["request"]["kind"].as_str().unwrap(),
        s["request"]["message"].as_str().unwrap()
    );

    // Written as a prompt while no request was open: the question is new, so it is refused.
    let r = w.api(
        &env,
        json!({"cmd": "reply", "session": h, "text": "do it", "expect": "none"}),
    );
    assert_eq!(r["ok"], false);
    let err = r["error"].as_str().unwrap();
    assert!(
        err.starts_with("STALE: ") && err.contains("now asks"),
        "{err}"
    );
    assert_eq!(w.session(&env, "G", &h)["activity"], "waiting");

    // Answering the question it showed goes through.
    let r = w.ok(
        &env,
        json!({"cmd": "reply", "session": h, "text": "1", "expect": key}),
    );
    assert_eq!(r["result"], "answered");
    let s = env.wait_activity("G", &h, &["unread"], 10);
    assert!(s["last_message"].as_str().unwrap().contains("a.txt"), "{s}");

    // An answer to a request that is gone (the turn was cancelled) is refused too.
    let h2 = run(&env, "permission");
    let s = env.wait_activity("G", &h2, &["waiting"], 10);
    let key = format!("permission:{}", s["request"]["message"].as_str().unwrap());
    env.dk_ok(&["cancel", &h2]);
    env.wait_activity("G", &h2, &["idle", "unread"], 10);
    let r = w.api(
        &env,
        json!({"cmd": "reply", "session": h2, "text": "1", "expect": key}),
    );
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("is gone"), "{r}");
    let s = w.session(&env, "G", &h2);
    assert!(
        s["queued"].as_array().map(|q| q.is_empty()).unwrap_or(true),
        "{s}"
    );
}

#[test]
fn the_goal_list_does_not_mark_sessions_read_and_opening_one_does() {
    let env = Env::new();
    goal(&env);
    let w = web(&env);
    let h = run(&env, "hello");
    env.wait_activity("G", &h, &["unread"], 15);
    for _ in 0..3 {
        assert_eq!(w.session(&env, "G", &h)["activity"], "unread");
    }
    w.ok(&env, json!({"cmd": "seen", "session": h}));
    assert_eq!(w.session(&env, "G", &h)["activity"], "idle");
}

#[test]
fn the_page_hears_about_changes() {
    let env = Env::new();
    goal(&env);
    let w = web(&env);
    let mut s = TcpStream::connect(("127.0.0.1", w.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(
        s,
        "GET /api/events HTTP/1.1\r\nHost: {}\r\nCookie: dk_token={}\r\n\r\n",
        w.host(),
        w.token
    )
    .unwrap();
    let mut seen = String::new();
    let mut buf = [0u8; 4096];
    // The headers arrive first; then start a session and wait for a change event.
    let n = s.read(&mut buf).unwrap();
    seen.push_str(&String::from_utf8_lossy(&buf[..n]));
    assert!(seen.contains("text/event-stream"), "{seen}");
    run(&env, "hello");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !seen.contains("event: change") {
        assert!(Instant::now() < deadline, "{seen}");
        let n = s.read(&mut buf).unwrap();
        seen.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
}

#[test]
fn goals_are_created_and_finished_from_the_web_ui() {
    let env = Env::new();
    env.repo("api", "main");
    env.repo("web", "main");
    let w = web(&env);
    let r = w.ok(&env, json!({"cmd": "repos"}));
    assert_eq!(r["repos"], json!(["api", "web"]));
    assert_eq!(r["harness"], "claude");

    w.ok(
        &env,
        json!({"cmd": "new", "slug": "W", "text": "Ship it\n\nDetails.", "repos": ["api"]}),
    );
    assert!(env.root.join("goals/W/api/.git").exists());
    assert!(env.events().contains("\"event\":\"goal.created\""));
    let r = w.api(
        &env,
        json!({"cmd": "new", "slug": "W", "text": "again", "repos": []}),
    );
    assert_eq!(r["ok"], false);

    // Asking for another harness than the project's is refused.
    let r = w.api(
        &env,
        json!({"cmd": "run", "slug": "W", "harness": "opencode", "prompt": ""}),
    );
    assert_eq!(r["ok"], false);
    assert!(
        r["error"]
            .to_string()
            .contains("the harness is set per project"),
        "{r}"
    );

    // Started from the page with no prompt: the default prompt, in the project's harness.
    let r = w.ok(&env, json!({"cmd": "run", "slug": "W", "prompt": ""}));
    let id = r["id"].as_str().unwrap().to_string();
    let s = env.wait_activity("W", &id, &["unread"], 15);
    assert_eq!(s["harness"], "claude");
    assert!(
        s["last_message"].as_str().unwrap().contains("Read GOAL.md"),
        "{s}"
    );

    std::fs::write(env.root.join("goals/W/api/wip.txt"), "x").unwrap();
    let r = w.ok(&env, json!({"cmd": "done", "slug": "W", "force": false}));
    assert_eq!(r["closed"], false);
    let reasons = r["reasons"].to_string();
    assert!(reasons.contains("uncommitted changes"), "{reasons}");
    assert!(env.root.join("goals/W").exists());

    let r = w.ok(&env, json!({"cmd": "done", "slug": "W", "force": true}));
    assert_eq!(r["closed"], true, "{r}");
    assert!(!env.root.join("goals/W").exists());
    assert!(env.root.join("goals/.archive/W/GOAL.md").exists());
}

#[test]
fn a_taken_port_leaves_dk_serve_running_without_the_web_ui() {
    let env = Env::new();
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port();
    env.dk_ok(&["serve", "stop"]); // `dk init` started one on a free port
    let out = env
        .cmd(&env.root, &["ls"])
        .env("DOCKET_WEB_PORT", port.to_string())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let log = env.base().join("st/serve.log");
    assert!(wait_for(5, || std::fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("web UI not available")));
    assert!(!env.base().join("st/web.json").exists());
    env.dk_ok(&["ls"]);
    let out = env.dk(&["web", "--print"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no web UI"), "{}", stderr(&out));
}

#[test]
fn dk_web_prints_a_login_link() {
    let env = Env::new();
    let w = web(&env);
    let url = env.dk_ok(&["web", "--print"]);
    assert_eq!(
        url.trim(),
        format!("http://127.0.0.1:{}/login?token={}", w.port, w.token)
    );
}

/// The page's start dialog: a session without a prompt, whose commands are known before I write one.
fn start(env: &Env, w: &Web) -> (String, Value) {
    let r = w.ok(env, json!({"cmd": "start", "slug": "G"}));
    let id = r["id"].as_str().unwrap().to_string();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let s = w.session(env, "G", &id);
        if s["commands"].is_array() {
            return (id, r);
        }
        assert!(Instant::now() < deadline, "no commands announced: {s:#}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_session_started_without_a_prompt_offers_its_commands_and_takes_a_reply_as_its_first_prompt() {
    let env = Env::new();
    goal(&env);
    let w = web(&env);
    let (id, r) = start(&env, &w);
    assert!(
        r["default_prompt"].as_str().unwrap().contains("GOAL.md"),
        "{r}"
    );

    // Hosted and idle, with the commands as the adapter announced them, and no turn.
    let s = w.session(&env, "G", &id);
    assert_eq!(s["place"], "hosted", "{s:#}");
    assert_eq!(s["activity"], "idle", "{s:#}");
    assert_eq!(
        s["commands"],
        json!([
            {"name": "review", "description": "Review the change", "hint": "what to review"},
            {"name": "init", "description": "Write AGENTS.md", "hint": null}
        ])
    );
    std::thread::sleep(Duration::from_millis(500));
    let ev = env.events();
    let mine: Vec<&str> = ev.lines().filter(|l| l.contains(&id)).collect();
    assert_eq!(mine.len(), 1, "{ev}");
    assert!(
        mine[0].contains("\"event\":\"session.started\"")
            && mine[0].contains("\"activity\":\"idle\""),
        "{ev}"
    );

    // The first prompt is a reply; a command reaches the agent as typed.
    w.ok(
        &env,
        json!({"cmd": "reply", "session": id, "text": "/review the retry", "expect": "none"}),
    );
    let s = env.wait_activity("G", &id, &["unread"], 20);
    assert_eq!(s["last_message"], "echo: /review the retry");

    // A new announcement replaces the list.
    w.ok(
        &env,
        json!({"cmd": "reply", "session": id, "text": "commands", "expect": "none"}),
    );
    env.wait_activity("G", &id, &["unread"], 20);
    let s = w.session(&env, "G", &id);
    assert_eq!(
        s["commands"],
        json!([{"name": "deploy", "description": "Deploy it", "hint": null}]),
        "{s:#}"
    );
}

#[test]
fn cancelling_the_start_dialog_closes_the_session_for_good() {
    let env = Env::new();
    goal(&env);
    let w = web(&env);
    let (id, _) = start(&env, &w);
    w.ok(&env, json!({"cmd": "close", "session": id}));
    let rec = env.root.join(format!("goals/G/.goal/sessions/{id}.toml"));
    // The adapter's exit, after the close, must not save the record without its mark.
    std::thread::sleep(Duration::from_millis(1500));
    let s = w.session(&env, "G", &id);
    assert_eq!(s["closed"], true, "{s:#}");
    assert_eq!(s["place"], "ended", "{s:#}");
    let text = std::fs::read_to_string(&rec).unwrap();
    assert!(text.contains("closed = "), "{text}");
}
