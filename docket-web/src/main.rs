//! `dk-web`: docket's GUI. Serves the page on localhost and passes the core's protocol through to `dk serve`
//! (docs/specs/gui.md). It holds no state about sessions.

use anyhow::{anyhow, bail, Context, Result};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use clap::Parser;
use docket::client::NOT_RUNNING;
use docket::protocol::{self, Ctx};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

#[derive(Parser)]
#[command(
    name = "dk-web",
    version,
    about = "docket's GUI: a web UI on localhost, a client of dk serve"
)]
struct Cli {
    /// The port on 127.0.0.1 (0 picks a free one).
    #[arg(long, default_value_t = 7766)]
    port: u16,
    /// Open the URL in the browser.
    #[arg(long)]
    open: bool,
}

struct App {
    token: String,
    sock: PathBuf,
    hosts: Vec<String>,
    origins: Vec<String>,
}

fn main() {
    let cli = Cli::parse();
    if std::env::var("DOCKET_SESSION").is_ok_and(|s| !s.is_empty()) {
        eprintln!("dk-web: dk-web refuses to start inside a session");
        std::process::exit(1);
    }
    for v in docket::names::IDENTITY_VARS {
        std::env::remove_var(v);
    }
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    if let Err(e) = rt.block_on(run(cli)) {
        eprintln!("dk-web: {e:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let token = token(&docket::paths::state_dir())?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", cli.port))
        .await
        .with_context(|| format!("cannot listen on 127.0.0.1:{}", cli.port))?;
    let port = listener.local_addr()?.port();
    let hosts = vec![format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let origins = hosts.iter().map(|h| format!("http://{h}")).collect();
    let app = Arc::new(App {
        token,
        sock: docket::paths::socket_path(),
        hosts,
        origins,
    });
    let url = format!("http://127.0.0.1:{port}/?token={}", app.token);
    println!("dk-web on {url}");
    if cli.open {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let _ = std::process::Command::new(opener).arg(&url).spawn();
    }
    let router = Router::new()
        .route("/", get(|| file("index.html")))
        .route(
            "/{*path}",
            get(|axum::extract::Path(p): axum::extract::Path<String>| file_owned(p)),
        )
        .route("/api/op", post(op))
        .route("/api/stream", get(stream))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app);
    let stop = async {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    };
    axum::serve(listener, router)
        .with_graceful_shutdown(stop)
        .await?;
    Ok(())
}

/// The token in `web-token` in the state folder, made on first start.
fn token(state: &Path) -> Result<String> {
    let path = state.join("web-token");
    if let Ok(t) = std::fs::read_to_string(&path) {
        let t = t.trim().to_string();
        if t.len() == 64 && t.chars().all(|c| c.is_ascii_hexdigit()) {
            return Ok(t);
        }
    }
    std::fs::create_dir_all(state)?;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let t: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let _ = std::fs::remove_file(&path);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    std::io::Write::write_all(&mut f, t.as_bytes())?;
    Ok(t)
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn has_cookie(headers: &HeaderMap, token: &str) -> bool {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().strip_prefix("dk_token="))
        .any(|t| same(t, token))
}

const UNAUTHORIZED: &str = "<!doctype html><meta charset=utf-8><title>docket</title>\
<p style=\"font-family:system-ui\">Open the URL <code>dk-web</code> printed when it started; it carries the token.</p>";

/// Every request: the right `Host`, then the token (from `/?token=`, which sets the cookie, or the cookie).
async fn guard(State(app): State<Arc<App>>, req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if !app.hosts.iter().any(|h| h == host) {
        return (StatusCode::FORBIDDEN, "dk-web: wrong Host\n").into_response();
    }
    if req.uri().path() == "/" {
        let given = req
            .uri()
            .query()
            .unwrap_or("")
            .split('&')
            .find_map(|kv| kv.strip_prefix("token="));
        if let Some(t) = given {
            if same(t, &app.token) {
                return Response::builder()
                    .status(StatusCode::SEE_OTHER)
                    .header(header::LOCATION, "/")
                    .header(
                        header::SET_COOKIE,
                        format!("dk_token={}; HttpOnly; SameSite=Strict; Path=/", app.token),
                    )
                    .body(Body::empty())
                    .unwrap();
            }
        }
    }
    if !has_cookie(req.headers(), &app.token) {
        return (StatusCode::UNAUTHORIZED, Html(UNAUTHORIZED)).into_response();
    }
    next.run(req).await
}

/// The page's files, embedded at compile time.
fn asset(path: &str) -> Option<(&'static str, &'static str)> {
    Some(match path {
        "index.html" => (
            "text/html; charset=utf-8",
            include_str!("../web/index.html"),
        ),
        "app.js" => (
            "text/javascript; charset=utf-8",
            include_str!("../web/app.js"),
        ),
        "style.css" => ("text/css; charset=utf-8", include_str!("../web/style.css")),
        "vendor/preact-htm.js" => (
            "text/javascript; charset=utf-8",
            include_str!("../web/vendor/preact-htm.js"),
        ),
        "vendor/marked.js" => (
            "text/javascript; charset=utf-8",
            include_str!("../web/vendor/marked.js"),
        ),
        "vendor/purify.js" => (
            "text/javascript; charset=utf-8",
            include_str!("../web/vendor/purify.js"),
        ),
        // Spike (docs/spikes/terminal.md): libghostty's VT parser as WASM, with an xterm.js-like API.
        "vendor/ghostty-web.js" => (
            "text/javascript; charset=utf-8",
            include_str!("../web/vendor/ghostty-web.js"),
        ),
        "vendor/__vite-browser-external-2447137e.js" => (
            "text/javascript; charset=utf-8",
            include_str!("../web/vendor/__vite-browser-external-2447137e.js"),
        ),
        _ => return None,
    })
}

async fn file(path: &str) -> Response {
    match asset(path) {
        Some((ty, body)) => (
            [
                (header::CONTENT_TYPE, ty),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            body,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "not found\n").into_response(),
    }
}

async fn file_owned(path: String) -> Response {
    file(&path).await
}

/// A core request from the page, with `ctx` set: dk-web acts as me.
fn with_ctx(text: &str) -> Result<Value> {
    let mut v: Value = serde_json::from_str(text).map_err(|e| anyhow!("not JSON: {e}"))?;
    let Some(obj) = v.as_object_mut() else {
        bail!("a request is a JSON object");
    };
    if !obj.get("op").is_some_and(Value::is_string) {
        bail!("a request needs op");
    }
    let ctx = Ctx {
        cwd: docket::paths::home(),
        ..Ctx::default()
    };
    obj.insert("ctx".into(), serde_json::to_value(ctx)?);
    Ok(v)
}

fn json_response(status: StatusCode, v: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        v.to_string(),
    )
        .into_response()
}

/// `POST /api/op`: one request, passed through; the response comes back unchanged.
async fn op(State(app): State<Arc<App>>, body: String) -> Response {
    let req = match with_ctx(&body) {
        Ok(v) => v,
        Err(e) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({"ok": false, "error": format!("{e:#}")}),
            )
        }
    };
    if req["op"].as_str().is_some_and(protocol::is_streaming) {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({"ok": false, "error": "a streaming operation goes to /api/stream"}),
        );
    }
    let Ok(stream) = UnixStream::connect(&app.sock).await else {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"ok": false, "error": NOT_RUNNING}),
        );
    };
    let (r, mut w) = stream.into_split();
    let mut line = req.to_string();
    line.push('\n');
    if w.write_all(line.as_bytes()).await.is_err() {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"ok": false, "error": NOT_RUNNING}),
        );
    }
    let mut resp = String::new();
    let _ = BufReader::new(r).read_line(&mut resp).await;
    if resp.trim().is_empty() {
        return json_response(
            StatusCode::BAD_GATEWAY,
            json!({"ok": false, "error": "dk serve closed the connection"}),
        );
    }
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        resp.trim_end().to_string(),
    )
        .into_response()
}

/// `GET /api/stream`: a WebSocket for one streaming request (`watch`, `attach`, `term_attach`).
async fn stream(State(app): State<Arc<App>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if !app.origins.iter().any(|o| o == origin) {
        return (StatusCode::FORBIDDEN, "dk-web: wrong Origin\n").into_response();
    }
    ws.on_upgrade(move |sock| relay(app, sock))
}

fn text(v: Value) -> Message {
    Message::Text(v.to_string().into())
}

async fn relay(app: Arc<App>, ws: WebSocket) {
    let (mut tx, mut rx) = ws.split();
    let first = match rx.next().await {
        Some(Ok(Message::Text(t))) => t.to_string(),
        _ => return,
    };
    let req = match with_ctx(&first) {
        Ok(v) => v,
        Err(e) => {
            let _ = tx
                .send(text(json!({"type": "fatal", "message": format!("{e:#}")})))
                .await;
            let _ = tx.close().await;
            return;
        }
    };
    let Ok(stream) = UnixStream::connect(&app.sock).await else {
        let _ = tx
            .send(text(json!({"type": "fatal", "message": NOT_RUNNING})))
            .await;
        let _ = tx.close().await;
        return;
    };
    let (r, mut w) = stream.into_split();
    let mut line = req.to_string();
    line.push('\n');
    if w.write_all(line.as_bytes()).await.is_err() {
        let _ = tx
            .send(text(json!({"type": "fatal", "message": NOT_RUNNING})))
            .await;
        let _ = tx.close().await;
        return;
    }
    let mut lines = BufReader::new(r).lines();
    loop {
        tokio::select! {
            l = lines.next_line() => match l {
                Ok(Some(l)) => {
                    if tx.send(Message::Text(l.into())).await.is_err() {
                        break;
                    }
                }
                _ => {
                    let _ = tx.close().await;
                    break;
                }
            },
            m = rx.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    let mut l = t.to_string();
                    l.push('\n');
                    if w.write_all(l.as_bytes()).await.is_err() {
                        let _ = tx.close().await;
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
}
