//! docket's GUI: serves the page on localhost and passes the core's protocol through to `dk serve`
//! (docs/specs/gui.md). It holds no state about sessions. The `dk-web` binary and the app (docs/specs/app.md) run it.

use anyhow::{anyhow, bail, Context, Result};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use docket::client::not_running;
use docket::protocol::{self, Ctx};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

pub(crate) struct App {
    token: String,
    /// The cookie's name: cookies are shared by all ports of a host.
    cookie: String,
    sock: PathBuf,
    hosts: Vec<String>,
    origins: Vec<String>,
}

/// Settle the instance and refuse to run inside a session of it, as `dk serve` does. `name` is the program, for the
/// message. Call it first, while the process has one thread.
pub fn settle(name: &str) -> Result<()> {
    docket::instance::init(docket::instance::Role::Client)?;
    docket::instance::make_folder()?;
    if std::env::var("DOCKET_SESSION").is_ok_and(|s| !s.is_empty()) {
        bail!("{name} refuses to start inside a session");
    }
    for v in docket::names::IDENTITY_VARS {
        std::env::remove_var(v);
    }
    Ok(())
}

/// The port to listen on.
#[derive(Clone, Copy, Debug)]
pub enum Port {
    /// This one, or fail.
    Exactly(u16),
    /// This one, else any free one.
    Prefer(u16),
}

/// The GUI, listening on 127.0.0.1 and not yet serving.
pub struct Bridge {
    listener: tokio::net::TcpListener,
    app: Arc<App>,
    pub port: u16,
}

impl Bridge {
    /// Listen on 127.0.0.1.
    pub async fn bind(port: Port) -> Result<Bridge> {
        let token = token(&docket::paths::state_dir())?;
        let listener = match port {
            Port::Exactly(p) => tokio::net::TcpListener::bind(("127.0.0.1", p))
                .await
                .with_context(|| format!("cannot listen on 127.0.0.1:{p}"))?,
            Port::Prefer(p) => match tokio::net::TcpListener::bind(("127.0.0.1", p)).await {
                Ok(l) => l,
                Err(_) => tokio::net::TcpListener::bind(("127.0.0.1", 0))
                    .await
                    .context("cannot listen on 127.0.0.1")?,
            },
        };
        let port = listener.local_addr()?.port();
        let hosts = vec![format!("127.0.0.1:{port}"), format!("localhost:{port}")];
        let origins = hosts.iter().map(|h| format!("http://{h}")).collect();
        let app = Arc::new(App {
            token,
            cookie: format!("dk_token_{port}"),
            sock: docket::paths::socket_path(),
            hosts,
            origins,
        });
        Ok(Bridge {
            listener,
            app,
            port,
        })
    }

    /// The page's address without the token.
    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The page's address with the token, which logs in.
    pub fn url(&self) -> String {
        format!("{}/?token={}", self.origin(), self.app.token)
    }

    /// The cookie `/?token=` sets, as its name and value: a client that holds the page's browser can set it there and
    /// open the page without the token in its address.
    pub fn cookie(&self) -> (String, String) {
        (self.app.cookie.clone(), self.app.token.clone())
    }

    /// Serve until `stop` completes, or until a development instance's source folder is gone.
    pub async fn serve(self, stop: impl Future<Output = ()> + Send + 'static) -> Result<()> {
        let app = self.app;
        let router = Router::new()
            .route("/", get(index))
            .route(
                "/{*path}",
                get(|axum::extract::Path(p): axum::extract::Path<String>| file_owned(p)),
            )
            .route("/api/op", post(op))
            .route("/api/icon", get(icon))
            .route("/api/stream", get(stream))
            .layer(middleware::from_fn_with_state(app.clone(), guard))
            .with_state(app);
        let stop = async {
            tokio::select! {
                _ = stop => {}
                // Open pages would hold a graceful stop up.
                _ = docket::instance::source_gone() => std::process::exit(0),
            }
        };
        axum::serve(self.listener, router)
            .with_graceful_shutdown(stop)
            .await?;
        Ok(())
    }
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

fn has_cookie(headers: &HeaderMap, name: &str, token: &str) -> bool {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .any(|(k, t)| k == name && same(t, token))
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
                        format!(
                            "{}={}; HttpOnly; SameSite=Strict; Path=/",
                            app.cookie, app.token
                        ),
                    )
                    .body(Body::empty())
                    .unwrap();
            }
        }
    }
    if !has_cookie(req.headers(), &app.cookie, &app.token) {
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
        // The office (docs/specs/office.md).
        "office.js" => (
            "text/javascript; charset=utf-8",
            include_str!("../web/office.js"),
        ),
        "office-sprites.js" => (
            "text/javascript; charset=utf-8",
            include_str!("../web/office-sprites.js"),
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

/// The page. For a development instance its title and a bar at the top name the instance, so that nobody takes it for
/// the docket they use (docs/specs/instances.md).
async fn index() -> Response {
    let mut resp = file("index.html").await;
    if let Some(name) = docket::instance::development_name(docket::instance::current()) {
        *resp.body_mut() = Body::from(development_page(include_str!("../web/index.html"), &name));
    }
    resp
}

fn development_page(page: &str, name: &str) -> String {
    let name = name
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let bar = format!(
        "<body class=\"development\">\n  <div class=\"instance\" data-testid=\"instance\">development docket <b>{name}</b></div>"
    );
    page.replace(
        "<title>docket</title>",
        &format!("<title>{name} · development docket</title>"),
    )
    .replace("<body>", &bar)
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
    match ask(&app, &req).await {
        Ok(resp) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            resp,
        )
            .into_response(),
        Err((status, error)) => json_response(status, json!({"ok": false, "error": error})),
    }
}

/// Send one request to `dk serve` and return its response line, or the status and error to answer with.
async fn ask(app: &App, req: &Value) -> Result<String, (StatusCode, String)> {
    let down = (StatusCode::SERVICE_UNAVAILABLE, not_running());
    let Ok(stream) = UnixStream::connect(&app.sock).await else {
        return Err(down);
    };
    let (r, mut w) = stream.into_split();
    let mut line = req.to_string();
    line.push('\n');
    if w.write_all(line.as_bytes()).await.is_err() {
        return Err(down);
    }
    let mut resp = String::new();
    let _ = BufReader::new(r).read_line(&mut resp).await;
    if resp.trim().is_empty() {
        return Err((
            StatusCode::BAD_GATEWAY,
            "dk serve closed the connection".into(),
        ));
    }
    Ok(resp.trim_end().to_string())
}

/// `GET /api/icon?space=<space>&v=<token>[&on=<machine>]`: a bot's or project's icon image (docs/specs/icons.md). The headers keep
/// an SVG from running script in this origin.
async fn icon(State(app): State<Arc<App>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let mut resp = match icon_image(&app, &q).await {
        Ok(r) => r,
        Err((status, error)) => (status, format!("{error}\n")).into_response(),
    };
    let h = resp.headers_mut();
    h.entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp
}

async fn icon_image(
    app: &App,
    q: &HashMap<String, String>,
) -> Result<Response, (StatusCode, String)> {
    use base64::Engine;
    let space = q.get("space").map(String::as_str).unwrap_or_default();
    let mut req = json!({"op": "icon_read", "space": space});
    if let Some(on) = q.get("on") {
        req["on"] = json!(on);
    }
    let req =
        with_ctx(&req.to_string()).map_err(|e| (StatusCode::BAD_REQUEST, format!("{e:#}")))?;
    let resp = ask(app, &req).await?;
    let bad = |e: String| (StatusCode::BAD_GATEWAY, e);
    let resp: Value = serde_json::from_str(&resp).map_err(|e| bad(e.to_string()))?;
    if resp["ok"] != true {
        let e = resp["error"].as_str().unwrap_or("no icon image");
        return Err((StatusCode::NOT_FOUND, e.to_string()));
    }
    let d = &resp["data"];
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(d["data"].as_str().unwrap_or_default())
        .map_err(|e| bad(e.to_string()))?;
    let mime = HeaderValue::from_str(d["mime"].as_str().unwrap_or_default())
        .map_err(|e| bad(e.to_string()))?;
    let mut r = Body::from(bytes).into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, mime);
    if q.get("v").map(String::as_str) == d["v"].as_str() {
        r.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=31536000, immutable"),
        );
    }
    Ok(r)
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
            .send(text(json!({"type": "fatal", "message": not_running()})))
            .await;
        let _ = tx.close().await;
        return;
    };
    let (r, mut w) = stream.into_split();
    let mut line = req.to_string();
    line.push('\n');
    if w.write_all(line.as_bytes()).await.is_err() {
        let _ = tx
            .send(text(json!({"type": "fatal", "message": not_running()})))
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
