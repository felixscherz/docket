//! The bridge and its security (docs/specs/gui.md, "The bridge", "Security"), against a real `dk serve`
//! with the fake agent.

#[path = "../../tests/common/mod.rs"]
mod common;

use common::Env;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::Once;
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::Message;

const NOT_RUNNING: &str = "dk serve is not running; start it with dk serve";

/// `dk` is a binary of the core package; build it when only docket-web's tests are run.
fn build_dk() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let st = Command::new(cargo)
            .args(["build", "-q", "-p", "docket", "--bin", "dk"])
            .status()
            .unwrap();
        assert!(st.success(), "building dk failed");
    });
}

struct Web {
    child: Child,
    port: u16,
    token: String,
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn web_cmd(e: &Env) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_dk-web"));
    let root = e.root();
    c.env("HOME", root.join("home"))
        .env("DOCKET_CONFIG_DIR", root.join("config"))
        .env("DOCKET_STATE_DIR", root.join("state"))
        .env_remove("DOCKET_SESSION")
        .env_remove("DOCKET_FOR")
        .env_remove("DOCKET_SOCKET")
        .env_remove("XDG_STATE_HOME")
        .env_remove("XDG_CONFIG_HOME");
    c
}

fn start_web(e: &Env) -> Web {
    let mut child = web_cmd(e)
        .args(["--port", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let url = line
        .trim()
        .strip_prefix("dk-web on ")
        .unwrap_or_else(|| panic!("unexpected first line: {line:?}"))
        .to_string();
    let rest = url.strip_prefix("http://127.0.0.1:").unwrap();
    let (port, query) = rest.split_once("/?token=").unwrap();
    Web {
        child,
        port: port.parse().unwrap(),
        token: query.to_string(),
    }
}

struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.body))
    }
}

fn http(port: u16, method: &str, path: &str, headers: &[(&str, String)], body: &str) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        req.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let raw = String::from_utf8_lossy(&raw).to_string();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Resp {
        status,
        head: head.to_string(),
        body: body.to_string(),
    }
}

fn cookie(w: &Web) -> (&'static str, String) {
    ("Cookie", format!("dk_token_{}={}", w.port, w.token))
}

fn api(w: &Web, req: Value) -> Resp {
    http(w.port, "POST", "/api/op", &[cookie(w)], &req.to_string())
}

type Ws = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

fn ws_connect(w: &Web, origin: Option<&str>, with_cookie: bool) -> Result<Ws, tungstenite::Error> {
    let mut req = format!("ws://127.0.0.1:{}/api/stream", w.port)
        .into_client_request()
        .unwrap();
    if let Some(o) = origin {
        req.headers_mut().insert("Origin", o.parse().unwrap());
    }
    if with_cookie {
        req.headers_mut().insert(
            "Cookie",
            format!("dk_token_{}={}", w.port, w.token).parse().unwrap(),
        );
    }
    let (ws, _) = tungstenite::connect(req)?;
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_ref() {
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    }
    Ok(ws)
}

fn own_origin(w: &Web) -> String {
    format!("http://127.0.0.1:{}", w.port)
}

/// Messages until one satisfies `f`; panics when the stream closes first.
fn ws_until(ws: &mut Ws, what: &str, f: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        match ws.read() {
            Ok(Message::Text(t)) => {
                let v: Value = serde_json::from_str(t.as_str()).unwrap();
                let hit = f(&v);
                seen.push(v);
                if hit {
                    return seen;
                }
            }
            Ok(_) => {}
            Err(e) => panic!("stream ended ({e}) before {what}; saw {seen:#?}"),
        }
    }
    panic!("timed out waiting for {what}; saw {seen:#?}");
}

fn serving() -> Env {
    build_dk();
    Env::serving()
}

#[test]
fn without_the_cookie_every_request_is_refused_with_401() {
    let e = serving();
    let w = start_web(&e);
    assert_eq!(http(w.port, "GET", "/", &[], "").status, 401);
    assert_eq!(http(w.port, "GET", "/app.js", &[], "").status, 401);
    assert_eq!(
        http(w.port, "POST", "/api/op", &[], r#"{"op":"ping"}"#).status,
        401
    );
    let bad = ("Cookie", format!("dk_token_{}=0000", w.port));
    assert_eq!(http(w.port, "GET", "/", &[bad], "").status, 401);
    assert_eq!(http(w.port, "GET", "/?token=nope", &[], "").status, 401);
    match ws_connect(&w, Some(&own_origin(&w)), false) {
        Err(tungstenite::Error::Http(r)) => assert_eq!(r.status(), 401),
        other => panic!("expected 401, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn the_token_url_sets_the_cookie_and_redirects() {
    let e = serving();
    let w = start_web(&e);
    let r = http(w.port, "GET", &format!("/?token={}", w.token), &[], "");
    assert_eq!(r.status, 303, "{}", r.head);
    let head = r.head.to_ascii_lowercase();
    assert!(
        head.contains("location: /\r\n") || head.ends_with("location: /"),
        "{}",
        r.head
    );
    assert!(
        r.head.contains(&format!(
            "dk_token_{}={}; HttpOnly; SameSite=Strict; Path=/",
            w.port, w.token
        )),
        "{}",
        r.head
    );
    let page = http(w.port, "GET", "/", &[cookie(&w)], "");
    assert_eq!(page.status, 200);
    assert!(page.body.contains("/app.js"));
    for f in [
        "/app.js",
        "/office.js",
        "/office-sprites.js",
        "/style.css",
        "/vendor/preact-htm.js",
        "/vendor/marked.js",
        "/vendor/purify.js",
    ] {
        assert_eq!(http(w.port, "GET", f, &[cookie(&w)], "").status, 200, "{f}");
    }
}

#[test]
fn a_foreign_host_is_refused_with_403() {
    let e = serving();
    let w = start_web(&e);
    for host in [
        "evil.example:7766".to_string(),
        format!("evil.example:{}", w.port),
        "127.0.0.1".into(),
    ] {
        let r = http(
            w.port,
            "GET",
            &format!("/?token={}", w.token),
            &[("Host", host.clone())],
            "",
        );
        assert_eq!(r.status, 403, "{host}");
        let r = http(
            w.port,
            "POST",
            "/api/op",
            &[("Host", host.clone()), cookie(&w)],
            r#"{"op":"ping"}"#,
        );
        assert_eq!(r.status, 403, "{host}");
    }
    let ok = http(
        w.port,
        "GET",
        "/",
        &[("Host", format!("localhost:{}", w.port)), cookie(&w)],
        "",
    );
    assert_eq!(ok.status, 200);
}

#[test]
fn a_foreign_origin_on_the_websocket_is_refused_with_403() {
    let e = serving();
    let w = start_web(&e);
    for origin in [
        Some("http://evil.example"),
        Some("http://127.0.0.1:1"),
        None,
    ] {
        match ws_connect(&w, origin, true) {
            Err(tungstenite::Error::Http(r)) => assert_eq!(r.status(), 403, "{origin:?}"),
            other => panic!("expected 403 for {origin:?}, got {:?}", other.map(|_| ())),
        }
    }
    let local = format!("http://localhost:{}", w.port);
    ws_connect(&w, Some(&local), true).unwrap();
}

#[test]
fn api_op_passes_requests_through_as_me() {
    let e = serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let w = start_web(&e);
    assert_eq!(
        api(&w, json!({"op": "ping"})).json(),
        json!({"ok": true, "data": "pong", "build": docket::BUILD})
    );

    // A ctx from the page is replaced: dk-web always acts as the owner.
    let r = api(
        &w,
        json!({"op": "session_new", "space": "w", "project": p, "ctx": {"caller": "bot:sneaky"}}),
    );
    assert_eq!(r.status, 200);
    let v = r.json();
    assert_eq!(v["ok"], true, "{v}");
    let id = v["data"].as_str().unwrap().to_string();
    let rec = e.record(&p.join("workspaces/w"), &id);
    assert_eq!(rec["started_by"].as_str(), Some(common::me().as_str()));

    // The core's response comes back unchanged, errors included.
    let ls = api(&w, json!({"op": "session_ls", "space": "w", "project": p})).json();
    assert_eq!(ls["ok"], true);
    assert_eq!(ls["data"][0]["sessions"][0]["id"], id.as_str());
    assert!(e
        .dk_in(&p, &["session", "ls"])
        .stdout
        .contains(ls["data"][0]["sessions"][0]["handle"].as_str().unwrap()));
    let err = api(&w, json!({"op": "send", "to": "nope", "text": "x"}));
    assert_eq!(err.status, 200);
    assert_eq!(err.json()["ok"], false);
    assert!(err.json()["error"].is_string());
    // A field the operation does not have is refused, not read as a default.
    let typo = api(&w, json!({"op": "session_ls", "space": "w", "projet": p})).json();
    assert_eq!(typo["ok"], false, "{typo}");
    assert!(typo["error"].as_str().unwrap().contains("projet"), "{typo}");

    let bad = http(w.port, "POST", "/api/op", &[cookie(&w)], "not json");
    assert_eq!(bad.status, 400);
    let streaming = api(&w, json!({"op": "watch"}));
    assert_eq!(streaming.status, 400);
}

#[test]
fn api_op_gives_503_when_dk_serve_is_down() {
    let mut e = serving();
    let w = start_web(&e);
    e.kill_serve();
    let r = api(&w, json!({"op": "ping"}));
    assert_eq!(r.status, 503);
    assert_eq!(r.json()["ok"], false);
    let error = r.json()["error"].as_str().unwrap().to_string();
    let sock = e.root().join("state/dk.sock");
    assert_eq!(error, format!("{NOT_RUNNING} (tried {})", sock.display()));
    e.start_serve();
    assert_eq!(api(&w, json!({"op": "ping"})).status, 200);
}

#[test]
fn a_websocket_attach_relays_replay_live_updates_and_prompts() {
    let e = serving();
    let p = e.project("proj", &["api"]);
    e.dk_in(&p, &["ws", "new", "w", "--repo", "api"]).ok();
    let id = Env::id(&e.dk_in(&p, &["session", "new", "w", "--prompt", "first"]));
    e.until("the first turn", || {
        e.log(&p.join("workspaces/w"), &id)
            .iter()
            .any(|l| l.to_string().contains("echo: first"))
    });
    let w = start_web(&e);
    let mut ws = ws_connect(&w, Some(&own_origin(&w)), true).unwrap();
    ws.send(Message::Text(
        json!({"op": "attach", "id": id}).to_string().into(),
    ))
    .unwrap();
    let seen = ws_until(&mut ws, "attached", |v| v["type"] == "attached");
    let replay = serde_json::to_string(&seen).unwrap();
    assert!(replay.contains("echo: first"), "{replay}");
    assert!(replay.contains("user_message_chunk"), "{replay}");

    ws.send(Message::Text(
        json!({"op": "prompt", "pid": 1, "blocks": [{"type": "text", "text": "second"}]})
            .to_string()
            .into(),
    ))
    .unwrap();
    let seen = ws_until(&mut ws, "the end of the turn", |v| {
        v["type"] == "end" && v["pid"] == 1
    });
    let live = serde_json::to_string(&seen).unwrap();
    assert!(live.contains("echo: second"), "{live}");
    assert_eq!(seen.last().unwrap()["stopReason"], "end_turn");
}

#[test]
fn a_websocket_watch_streams_snapshots() {
    let e = serving();
    e.bot("po");
    let w = start_web(&e);
    let mut ws = ws_connect(&w, Some(&own_origin(&w)), true).unwrap();
    ws.send(Message::Text(json!({"op": "watch"}).to_string().into()))
        .unwrap();
    let seen = ws_until(&mut ws, "a snapshot", |v| v["type"] == "snapshot");
    assert_eq!(seen.last().unwrap()["snapshot"]["bots"][0]["name"], "po");
}

#[test]
fn a_websocket_without_dk_serve_gets_fatal_and_closes() {
    let mut e = serving();
    let w = start_web(&e);
    e.kill_serve();
    let mut ws = ws_connect(&w, Some(&own_origin(&w)), true).unwrap();
    ws.send(Message::Text(json!({"op": "watch"}).to_string().into()))
        .unwrap();
    let seen = ws_until(&mut ws, "fatal", |v| v["type"] == "fatal");
    let message = seen.last().unwrap()["message"].as_str().unwrap();
    assert!(message.starts_with(NOT_RUNNING), "{message}");
    let closed = loop {
        match ws.read() {
            Ok(Message::Close(_)) | Err(_) => break true,
            Ok(_) => {}
        }
    };
    assert!(closed);
}

#[test]
fn the_websocket_closes_when_dk_serve_stops() {
    let mut e = serving();
    let w = start_web(&e);
    let mut ws = ws_connect(&w, Some(&own_origin(&w)), true).unwrap();
    ws.send(Message::Text(json!({"op": "watch"}).to_string().into()))
        .unwrap();
    ws_until(&mut ws, "a snapshot", |v| v["type"] == "snapshot");
    e.kill_serve();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match ws.read() {
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => assert!(Instant::now() < deadline, "the WebSocket stayed open"),
        }
    }
}

#[test]
fn the_token_is_kept_with_mode_0600_and_reused() {
    use std::os::unix::fs::PermissionsExt;
    let e = serving();
    let first = start_web(&e).token.clone();
    assert_eq!(first.len(), 64);
    let path = e.root().join("state/web-token");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), first);
    assert_eq!(start_web(&e).token, first);
}

#[test]
fn dk_web_refuses_to_start_inside_a_session() {
    build_dk();
    let e = Env::new();
    let out = web_cmd(&e)
        .env("DOCKET_SESSION", "3f9a1c2b7d10")
        .args(["--port", "0"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("dk-web refuses to start inside a session")
    );
}

/// docs/specs/projects.md, "The requests": ws_new is refused on /api/op and relayed on /api/stream, its lines
/// unchanged, to its result.
#[test]
fn ws_new_is_relayed_on_the_stream_to_its_result() {
    let e = serving();
    let p = e.project("proj", &["api"]);
    let t = std::fs::read_to_string(p.join("docket.toml")).unwrap();
    std::fs::write(
        p.join("docket.toml"),
        format!("setup = \"echo set up here\"\n{t}"),
    )
    .unwrap();
    let w = start_web(&e);
    let op = api(&w, json!({"op": "ws_new", "slug": "g", "project": p}));
    assert_eq!(op.status, 400);
    assert!(!p.join("workspaces/g").exists());
    let mut ws = ws_connect(&w, Some(&own_origin(&w)), true).unwrap();
    ws.send(Message::Text(
        json!({"op": "ws_new", "slug": "g", "project": p})
            .to_string()
            .into(),
    ))
    .unwrap();
    let seen = ws_until(&mut ws, "the result", |v| v["type"] == "result");
    assert!(
        seen.iter()
            .any(|v| v["type"] == "out" && v["text"] == "set up here"),
        "{seen:#?}"
    );
    let result = seen.last().unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["data"]["slug"], "g");
    assert!(p.join("workspaces/g/api/README.md").exists());
    // A failure is a result too.
    let mut ws = ws_connect(&w, Some(&own_origin(&w)), true).unwrap();
    ws.send(Message::Text(
        json!({"op": "ws_new", "slug": "g", "project": p})
            .to_string()
            .into(),
    ))
    .unwrap();
    let seen = ws_until(&mut ws, "the result", |v| v["type"] == "result");
    assert_eq!(seen.last().unwrap()["ok"], false);
}

#[test]
fn the_icon_route_serves_a_bots_image_and_guards_it() {
    build_dk();
    let e = Env::serving();
    let w = start_web(&e);
    let bot = e.bot("po");
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>1</script></svg>";
    let get = |path: &str, headers: &[(&str, String)]| http(w.port, "GET", path, headers, "");
    // No image yet.
    let r = get("/api/icon?space=bot%3Apo&v=x", &[cookie(&w)]);
    assert_eq!(r.status, 404);
    std::fs::write(bot.join("a.svg"), svg).unwrap();
    let image = bot.join("a.svg").display().to_string();
    let v = e
        .dk(&["bot", "icon", "po", "--image", &image, "--json"])
        .ok()
        .json();
    let token = v["icon"]["image"].as_str().unwrap().to_string();
    let path = format!("/api/icon?space=bot%3Apo&v={token}");

    assert_eq!(get(&path, &[]).status, 401);
    let r = get(&path, &[cookie(&w), ("Host", "evil.example".into())]);
    assert_eq!(r.status, 403);

    let has = |r: &Resp, line: &str| r.head.lines().any(|l| l.eq_ignore_ascii_case(line));
    let safe = |r: &Resp| {
        has(
            r,
            "content-security-policy: default-src 'none'; style-src 'unsafe-inline'; sandbox",
        ) && has(r, "x-content-type-options: nosniff")
    };
    let r = get(&path, &[cookie(&w)]);
    assert_eq!((r.status, r.body.as_str()), (200, svg));
    assert!(safe(&r), "{}", r.head);
    assert!(has(&r, "content-type: image/svg+xml"), "{}", r.head);
    assert!(
        has(&r, "cache-control: private, max-age=31536000, immutable"),
        "{}",
        r.head
    );
    let r = get("/api/icon?space=bot%3Apo&v=0000", &[cookie(&w)]);
    assert_eq!(r.status, 200);
    assert!(has(&r, "cache-control: no-store"), "{}", r.head);
    assert!(safe(&r), "{}", r.head);

    // A problem, and dk serve gone.
    std::fs::write(bot.join("a.svg"), "hello").unwrap();
    let r = get(&path, &[cookie(&w)]);
    assert_eq!(r.status, 404);
    assert!(
        r.body.contains("is not PNG, JPEG, GIF, WebP or SVG"),
        "{}",
        r.body
    );
    assert!(has(&r, "cache-control: no-store") && safe(&r), "{}", r.head);
    e.dk(&["serve", "stop"]).ok();
    assert_eq!(get(&path, &[cookie(&w)]).status, 503);
}

/// A `dk-web` with these arguments, and its first line.
fn web_line(mut c: Command, args: &[&str]) -> (Web, String) {
    let mut child = c
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let (port, token) = line
        .trim()
        .strip_prefix("dk-web on http://127.0.0.1:")
        .and_then(|r| r.split_once("/?token="))
        .unwrap_or_else(|| panic!("unexpected first line: {line:?}"));
    let w = Web {
        port: port.parse().unwrap(),
        token: token.to_string(),
        child,
    };
    (w, line)
}

fn page(w: &Web) -> String {
    http(w.port, "GET", "/", &[cookie(w)], "").body
}

#[test]
fn the_cookie_of_another_port_is_not_this_ones() {
    let e = serving();
    let w = start_web(&e);
    for name in ["dk_token".to_string(), format!("dk_token_{}", w.port ^ 1)] {
        let c = ("Cookie", format!("{name}={}", w.token));
        assert_eq!(http(w.port, "GET", "/", &[c], "").status, 401, "{name}");
    }
}

#[test]
fn a_development_build_takes_a_free_port_and_names_its_instance() {
    let e = serving();
    let (a, _) = web_line(web_cmd(&e), &[]);
    let (b, _) = web_line(web_cmd(&e), &[]);
    assert!(a.port != 7766 && b.port != 7766 && a.port != b.port);
    let name = e.root().file_name().unwrap().to_str().unwrap().to_string();
    for w in [&a, &b] {
        let p = page(w);
        assert!(
            p.contains(&format!("<title>{name} · development docket</title>")),
            "{p}"
        );
        assert!(
            p.contains(&format!("development docket <b>{name}</b>")),
            "{p}"
        );
    }
}

#[test]
fn an_installed_dk_web_names_only_a_development_instance() {
    build_dk();
    let web = |e: &Env, env: &[(&str, &str)]| {
        let bin = e.installed("dk-web", std::path::Path::new(env!("CARGO_BIN_EXE_dk-web")));
        let from = web_cmd(e);
        let mut c = Command::new(bin);
        for (k, v) in from.get_envs() {
            match v {
                Some(v) => c.env(k, v),
                None => c.env_remove(k),
            };
        }
        c.envs(env.iter().copied());
        web_line(c, &["--port", "0"]).0
    };
    let mine = Env::serving_installed();
    let w = web(&mine, &[]);
    let p = page(&w);
    assert!(
        p.contains("<title>docket</title>") && !p.contains("development docket"),
        "{p}"
    );
    // The same dk-web shown a development instance.
    let dev = Env::serving();
    let sock = dev.root().join("state/dk.sock").display().to_string();
    let w = web(&mine, &[("DOCKET_SOCKET", &sock)]);
    let name = dev
        .root()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(page(&w).contains(&format!("development docket <b>{name}</b>")));
    // It asks for that daemon.
    assert_eq!(api(&w, json!({"op": "ping"})).status, 200);
}

#[test]
fn dk_web_of_a_development_instance_ends_with_its_worktree() {
    let tmp = tempfile::Builder::new()
        .prefix("dk")
        .tempdir_in("/tmp")
        .unwrap();
    let tmp = tmp.path().canonicalize().unwrap();
    let debug = tmp.join("wt/target/debug");
    std::fs::create_dir_all(&debug).unwrap();
    std::fs::write(tmp.join("wt/target/CACHEDIR.TAG"), "# created by cargo\n").unwrap();
    common::copy_program(
        std::path::Path::new(env!("CARGO_BIN_EXE_dk-web")),
        &debug.join("dk-web"),
    );
    let mut c = Command::new(debug.join("dk-web"));
    for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("DOCKET_")) {
        c.env_remove(k);
    }
    c.env("HOME", tmp.join("h"))
        .env("DOCKET_TIMEOUT_SCALE", common::SCALE);
    let (mut w, _) = web_line(c, &[]);
    assert!(page(&w).contains("development docket <b>wt</b>"));
    std::fs::remove_dir_all(tmp.join("wt")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while w.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "dk-web still runs");
        std::thread::sleep(Duration::from_millis(50));
    }
}
