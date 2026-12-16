//! The web UI: `dk serve` serves the built frontend (`web/`) and a small API on 127.0.0.1.
//!
//! Access rules (docs/specs/docket.md, Web UI): only 127.0.0.1, a token turned into an
//! `HttpOnly`, `SameSite=Strict` cookie by `/login`, every `/api` request needs the cookie,
//! a foreign `Host` is refused, and so is a state-changing request from a foreign `Origin`.

use crate::server::Server;
use anyhow::Result;
use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::{self, Stream};
use rust_embed::RustEmbed;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;

#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

const COOKIE: &str = "dk_token";
pub const DEFAULT_PORT: u16 = 7766;

/// The requests the web UI may make; everything else stays CLI-only.
const ALLOWED: &[&str] = &[
    "history", "projects", "ls", "show", "seen", "repos", "run", "start", "reply", "cancel",
    "close", "new", "done",
];

#[derive(Clone)]
struct Ctx {
    server: Arc<Server>,
    token: String,
    port: u16,
}

/// The token guarding the web UI: made once, kept in the state directory, readable only by me.
pub fn token() -> Result<String> {
    let path = crate::paths::web_token_file();
    if let Ok(t) = std::fs::read_to_string(&path) {
        let t = t.trim().to_string();
        if t.len() >= 32 {
            return Ok(t);
        }
    }
    let mut bytes = [0u8; 32];
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let t: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::create_dir_all(crate::paths::state_dir())?;
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)?;
        std::io::Write::write_all(&mut f, t.as_bytes())?;
    }
    Ok(t)
}

fn port() -> u16 {
    if let Some(p) = std::env::var("DOCKET_WEB_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
    {
        return p;
    }
    crate::config::GlobalConfig::load()
        .ok()
        .and_then(|c| c.web_port)
        .unwrap_or(DEFAULT_PORT)
}

/// Serve the web UI until the process ends. If the port is taken, log it and return.
pub async fn serve(server: Arc<Server>) {
    if let Err(e) = serve_inner(server).await {
        let _ = std::fs::remove_file(crate::paths::web_file());
        eprintln!(
            "{} web UI not available: {e:#}",
            crate::paths::now_rfc3339()
        );
    }
}

async fn serve_inner(server: Arc<Server>) -> Result<()> {
    let token = token()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port()))
        .await
        .map_err(|e| anyhow::anyhow!("cannot listen on 127.0.0.1:{}: {e}", port()))?;
    let port = listener.local_addr()?.port();
    let url = format!("http://127.0.0.1:{port}");
    std::fs::write(
        crate::paths::web_file(),
        serde_json::to_string(&json!({"url": url, "port": port}))?,
    )?;
    eprintln!("{} web UI on {url}", crate::paths::now_rfc3339());
    let ctx = Ctx {
        server,
        token,
        port,
    };
    let app = Router::new()
        .route("/login", get(login))
        .route("/api/request", post(api_request))
        .route("/api/events", get(events))
        .fallback(get(asset))
        .layer(middleware::from_fn_with_state(ctx.clone(), guard))
        .with_state(ctx);
    axum::serve(listener, app).await?;
    Ok(())
}

fn refuse(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({"ok": false, "error": msg}))).into_response()
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_string())
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// Host, Origin, and token checks for every request.
async fn guard(State(ctx): State<Ctx>, req: Request, next: Next) -> Response {
    let hosts = [
        format!("127.0.0.1:{}", ctx.port),
        format!("localhost:{}", ctx.port),
    ];
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if !hosts.iter().any(|h| h == host) {
        return refuse(StatusCode::FORBIDDEN, "unknown host");
    }
    if req.method() != Method::GET && req.method() != Method::HEAD {
        if let Some(origin) = req.headers().get(header::ORIGIN) {
            let ok = origin
                .to_str()
                .map(|o| hosts.iter().any(|h| o == format!("http://{h}")))
                .unwrap_or(false);
            if !ok {
                return refuse(StatusCode::FORBIDDEN, "foreign origin");
            }
        }
    }
    if req.uri().path().starts_with("/api/") {
        let ok = cookie_token(req.headers())
            .map(|t| same(&t, &ctx.token))
            .unwrap_or(false);
        if !ok {
            return refuse(
                StatusCode::UNAUTHORIZED,
                "not logged in: open the web UI with `dk web`",
            );
        }
    }
    next.run(req).await
}

async fn login(State(ctx): State<Ctx>, Query(q): Query<HashMap<String, String>>) -> Response {
    let given = q.get("token").cloned().unwrap_or_default();
    if !same(&given, &ctx.token) {
        return (
            StatusCode::UNAUTHORIZED,
            "This link is not valid. Run `dk web` to open the web UI.",
        )
            .into_response();
    }
    let cookie = format!(
        "{COOKIE}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000",
        ctx.token
    );
    // Only a path on this site: never another host.
    let next = q
        .get("next")
        .filter(|n| n.starts_with('/') && !n.starts_with("//") && !n.contains('\\'))
        .cloned()
        .unwrap_or_else(|| "/".into());
    let mut r = Redirect::to(&next).into_response();
    r.headers_mut()
        .insert(header::SET_COOKIE, cookie.parse().unwrap());
    r
}

async fn api_request(State(ctx): State<Ctx>, Json(req): Json<Value>) -> Response {
    let cmd = req["cmd"].as_str().unwrap_or("");
    if !ALLOWED.contains(&cmd) {
        return refuse(StatusCode::BAD_REQUEST, "not available in the web UI");
    }
    match ctx.server.request(req).await {
        Ok(data) => Json(json!({"ok": true, "data": data})).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

/// A tick whenever something may have changed; the page fetches again.
async fn events() -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = crate::changes::subscribe();
    let s = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(n) => {
                    return Some((Ok(Event::default().event("change").data(n.to_string())), rx))
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Sse::new(s).keep_alive(KeepAlive::default())
}

async fn asset(req: Request) -> Response {
    let path = req.uri().path().trim_start_matches('/');
    let (file, path) = match Assets::get(path) {
        Some(f) if !path.is_empty() => (f, path.to_string()),
        _ => match Assets::get("index.html") {
            Some(f) => (f, "index.html".to_string()),
            None => return (StatusCode::NOT_FOUND, "web UI not built").into_response(),
        },
    };
    let mime = mime_guess::from_path(&path).first_or_octet_stream();
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    Response::builder()
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::CACHE_CONTROL, cache)
        .body(Body::from(file.data.into_owned()))
        .unwrap()
}
