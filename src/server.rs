//! `dk serve`: the Unix socket every other command talks to, one JSON request per line.

use crate::config::{self, UserConfig};
use crate::events;
use crate::host::{self, Answer, Host, PromptEnd, Push};
use crate::inventory::{self, BotStatus};
use crate::paths;
use crate::space::{self, Kind, Space};
use crate::workspaces;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

static NEXT_CLIENT: AtomicU64 = AtomicU64::new(1);

/// Who asked, and from where.
struct Ctx {
    cwd: PathBuf,
    caller: String,
    session: Option<String>,
    dir: Option<PathBuf>,
}

impl Ctx {
    fn from(v: &Value) -> Ctx {
        Ctx {
            cwd: PathBuf::from(v["cwd"].as_str().unwrap_or("/")),
            caller: v["caller"].as_str().unwrap_or("me").to_string(),
            session: v["session"].as_str().map(str::to_string),
            dir: v["dir"].as_str().map(PathBuf::from),
        }
    }
}

fn s(v: &Value, k: &str) -> Option<String> {
    v[k].as_str().map(str::to_string)
}

/// Run `dk serve` in the foreground.
pub async fn serve() -> Result<()> {
    if std::env::var_os("DOCKET_SESSION").is_some() {
        bail!("dk serve refuses to start inside a session (DOCKET_SESSION is set)");
    }
    for v in crate::names::IDENTITY_VARS {
        std::env::remove_var(v);
    }
    let sock = paths::socket_path();
    std::fs::create_dir_all(paths::state_dir())?;
    if sock.exists() {
        if UnixStream::connect(&sock).await.is_ok() {
            bail!("dk serve is already running");
        }
        std::fs::remove_file(&sock)?;
    }
    let listener = UnixListener::bind(&sock)?;
    paths::log(&format!(
        "dk serve {} listening on {}",
        env!("CARGO_PKG_VERSION"),
        sock.display()
    ));
    let host = Arc::new(Host::new());
    host.sweep();
    // Spike (docs/spikes/prs.md): poll the forge for every workspace's PRs.
    tokio::spawn(crate::forge::poller());
    let (stop_tx, mut stop_rx) = mpsc::channel::<()>(1);
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    loop {
        tokio::select! {
            r = listener.accept() => {
                if let Ok((stream, _)) = r {
                    let host = host.clone();
                    let stop_tx = stop_tx.clone();
                    tokio::spawn(async move {
                        if let Err(e) = connection(host, stream, stop_tx).await {
                            paths::log(&format!("connection: {e:#}"));
                        }
                    });
                }
            }
            _ = stop_rx.recv() => break,
            _ = tokio::signal::ctrl_c() => break,
            _ = term.recv() => break,
        }
    }
    host.shutdown().await;
    crate::terminal::kill_all();
    let _ = std::fs::remove_file(&sock);
    paths::log("dk serve stopped");
    Ok(())
}

async fn write_line(w: &mut (impl AsyncWriteExt + Unpin), v: &Value) -> Result<()> {
    let mut line = serde_json::to_vec(v)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await?;
    Ok(())
}

async fn connection(host: Arc<Host>, stream: UnixStream, stop_tx: mpsc::Sender<()>) -> Result<()> {
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();
    let Some(first) = lines.next_line().await? else {
        return Ok(());
    };
    let req: Value = serde_json::from_str(&first)?;
    let ctx = Ctx::from(&req["ctx"]);
    let op = req["op"].as_str().unwrap_or("").to_string();
    if op == "attach" {
        return attach(host, req, lines, w).await;
    }
    if op == "watch" {
        return watch(host, lines, w).await;
    }
    if op == "term_attach" {
        return term_attach(req, lines, w).await;
    }
    if op == "stop" {
        write_line(&mut w, &json!({"ok": true, "data": "stopping"})).await?;
        let _ = stop_tx.send(()).await;
        return Ok(());
    }
    let resp = match handle(&host, &op, &req, &ctx).await {
        Ok(Reply::Data(d)) => json!({"ok": true, "data": d}),
        Ok(Reply::Exit(d, code)) => json!({"ok": true, "data": d, "exit": code}),
        Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
    };
    write_line(&mut w, &resp).await
}

enum Reply {
    Data(Value),
    Exit(Value, i32),
}

fn data(v: impl Into<Value>) -> Result<Reply> {
    Ok(Reply::Data(v.into()))
}

fn user() -> Result<UserConfig> {
    config::load_user()
}

async fn handle(host: &Arc<Host>, op: &str, req: &Value, ctx: &Ctx) -> Result<Reply> {
    match op {
        "ping" => data("pong"),
        "init" => data(workspaces::init(&paths::absolute(&ctx.cwd, Path::new("."))).await?),
        "repo_add" => {
            let p = inventory::resolve_project(&user()?, s(req, "project").as_deref(), &ctx.cwd)?;
            data(workspaces::repo_add(&p, req["url"].as_str().unwrap_or("")).await?)
        }
        "ws_new" => {
            let p = inventory::resolve_project(&user()?, s(req, "project").as_deref(), &ctx.cwd)?;
            let repos: Vec<String> =
                serde_json::from_value(req["repos"].clone()).unwrap_or_default();
            let slug = s(req, "slug").unwrap_or_default();
            let (title, r, caller) = (s(req, "title"), s(req, "ref"), ctx.caller.clone());
            // Creation runs in dk serve: it completes even when the caller goes away.
            let task = tokio::spawn(async move {
                workspaces::ws_new(&p, &slug, &repos, title, r, &caller).await
            });
            data(task.await??)
        }
        "ws_add" => {
            let p = inventory::resolve_project(&user()?, s(req, "project").as_deref(), &ctx.cwd)?;
            let repos: Vec<String> =
                serde_json::from_value(req["repos"].clone()).unwrap_or_default();
            let slug = s(req, "slug").unwrap_or_default();
            let task = tokio::spawn(async move { workspaces::ws_add(&p, &slug, &repos).await });
            data(task.await??)
        }
        "ws_ls" => {
            let cfg = user()?;
            let projects = match s(req, "project") {
                Some(p) => vec![inventory::resolve_project(&cfg, Some(&p), &ctx.cwd)?],
                None => match inventory::resolve_project(&cfg, None, &ctx.cwd) {
                    Ok(p) => vec![p],
                    Err(_) => inventory::projects(&cfg)
                        .into_iter()
                        .filter(|p| p.available)
                        .map(|p| p.path)
                        .collect(),
                },
            };
            data(workspaces::ws_ls(&projects))
        }
        "ws_rm" => {
            let p = inventory::resolve_project(&user()?, s(req, "project").as_deref(), &ctx.cwd)?;
            let slug = s(req, "slug").unwrap_or_default();
            let force = req["force"].as_bool().unwrap_or(false);
            let space = space::workspace_space(&p, &slug);
            let own = ctx
                .session
                .as_ref()
                .is_some_and(|id| space.record_path(id).exists());
            let h = host.clone();
            let caller = ctx.caller.clone();
            let label = slug.clone();
            let msg_label = slug.clone();
            let task = tokio::spawn(async move {
                let r = workspaces::ws_rm(h, p, slug, force, caller.clone()).await;
                match &r {
                    Ok(m) => paths::log(m),
                    Err(e) => {
                        paths::log(&format!("deleting workspace {label}: {e:#}"));
                        events::emit(
                            "workspace.error",
                            Some(&space),
                            None,
                            json!({"by": caller, "reason": format!("{e:#}")}),
                        );
                    }
                }
                r
            });
            if own {
                data(format!(
                    "deleting workspace {msg_label}; dk serve finishes it"
                ))
            } else {
                data(task.await??)
            }
        }
        "bot_new" => data(bot_new(req, ctx).await?),
        "bot_add" => {
            let dir = paths::absolute(&ctx.cwd, Path::new(req["path"].as_str().unwrap_or(".")));
            let b = config::load_bot(&dir)?;
            crate::names::check_name("bot name", &b.name)?;
            let cfg = user()?;
            if inventory::matches_any(&cfg.bots, &dir) {
                return data(format!("{} is already in the inventory", dir.display()));
            }
            config::add_inventory_entry("bots", &dir)?;
            let space = space::bot_space(&user()?, &dir, &b);
            events::emit("bot.added", Some(&space), None, json!({"by": ctx.caller}));
            data(format!("added bot {} ({})", b.name, dir.display()))
        }
        "bot_ls" => data(bot_ls(host)?),
        "project_ls" => data(project_ls()?),
        "bot_rm" => bot_rm(host, req, ctx).await,
        "bot_start" => {
            let bot = space::find_bot_space(&user()?, req["name"].as_str().unwrap_or(""))?;
            data(host.bot_start(&bot, &ctx.caller, s(req, "prompt")).await?)
        }
        "bot_clear" => {
            let bot = space::find_bot_space(&user()?, req["name"].as_str().unwrap_or(""))?;
            data(host.bot_clear(&bot, &ctx.caller).await?)
        }
        "session_new" => {
            let cfg = user()?;
            let sp = space::parse_space(
                &cfg,
                req["space"].as_str().unwrap_or(""),
                s(req, "project").as_deref(),
                &ctx.cwd,
            )?;
            match s(req, "fork") {
                Some(f) => {
                    if req["harness"].is_string() {
                        bail!(
                            "--harness does not go with --fork: a fork keeps the source's harness"
                        );
                    }
                    let (fs, fr) = space::find_session(&cfg, &f)?;
                    if fs.dir != sp.dir {
                        bail!("session {f} is not in {}", sp.label());
                    }
                    data(
                        host.fork(&sp, &fr.id, &ctx.caller, s(req, "prompt"))
                            .await?,
                    )
                }
                None => data(
                    host.start_new(
                        &sp,
                        s(req, "harness").as_deref(),
                        &ctx.caller,
                        s(req, "prompt"),
                    )
                    .await?,
                ),
            }
        }
        "session_ls" => data(session_ls(host, req, ctx)?),
        "session_read" => {
            let (sp, r) = space::find_session(&user()?, req["id"].as_str().unwrap_or(""))?;
            let mut text = host::render_log(
                &host::read_log(&sp.log_path(&r.id)),
                req["all"].as_bool().unwrap_or(false),
            );
            let sess = host.sess(&sp, &r.id)?;
            if let Some((_, m, p)) = sess.open_request().await {
                text.push_str(&host::render_request(&m, &p));
            }
            data(text)
        }
        "session_send" => {
            let (sp, r) = space::find_session(&user()?, req["id"].as_str().unwrap_or(""))?;
            let sess = host.sess(&sp, &r.id)?;
            let text = req["text"].as_str().unwrap_or("").to_string();
            host.send(&sess, json!([{"type": "text", "text": text}]), None, None)
                .await?;
            data("sent")
        }
        "session_wait" => {
            let (sp, r) = space::find_session(&user()?, req["id"].as_str().unwrap_or(""))?;
            let sess = host.sess(&sp, &r.id)?;
            let code = host.wait(&sess, req["timeout"].as_f64()).await;
            let what = match code {
                0 => "turn ended",
                2 => "waiting for an answer",
                3 => "timed out",
                _ => "session not running",
            };
            Ok(Reply::Exit(json!(what), code))
        }
        "session_answer" => {
            let (sp, r) = space::find_session(&user()?, req["id"].as_str().unwrap_or(""))?;
            let sess = host.sess(&sp, &r.id)?;
            host.answer(
                &sess,
                &ctx.caller,
                req["rid"].as_u64(),
                Answer::Text(req["answer"].as_str().unwrap_or("").into()),
            )
            .await?;
            data("answered")
        }
        "session_stop" => {
            let (sp, r) = space::find_session(&user()?, req["id"].as_str().unwrap_or(""))?;
            host.stop(&sp, &r.id).await?;
            data(format!("stopped {}", host::handle_of(&r.id)))
        }
        "session_open" => {
            let (sp, r) = space::find_session(&user()?, req["id"].as_str().unwrap_or(""))?;
            data(host.handover(&sp, &r.id).await?)
        }
        "session_export" => {
            let (sp, r) = space::find_session(&user()?, req["id"].as_str().unwrap_or(""))?;
            data(host.export(&sp, &r.id).await?)
        }
        "notify" => {
            let cfg = user()?;
            let sp = ctx.dir.as_ref().and_then(|d| space::space_at(&cfg, d).ok());
            let rec = match (&sp, &ctx.session) {
                (Some(sp), Some(id)) => sp.record(id).ok(),
                _ => None,
            };
            events::emit(
                "notify",
                sp.as_ref(),
                rec.as_ref(),
                json!({"text": req["text"], "from": ctx.caller}),
            );
            data("notified")
        }
        // From the test drive (docs/feedback.md).
        "harness_ls" => {
            let cfg = user()?;
            let sp = match s(req, "space") {
                Some(sp) => space::parse_space(&cfg, &sp, s(req, "project").as_deref(), &ctx.cwd)?,
                None => project_as_space(&inventory::resolve_project(
                    &cfg,
                    s(req, "project").as_deref(),
                    &ctx.cwd,
                )?),
            };
            data(harness_ls(&sp)?)
        }
        "project_show" => {
            let p = inventory::resolve_project(&user()?, s(req, "project").as_deref(), &ctx.cwd)?;
            data(project_show(&p).await?)
        }
        // Spike (docs/spikes/prs.md).
        "pr_ls" => {
            let cfg = user()?;
            let spaces = match s(req, "workspace") {
                Some(w) => vec![space::parse_space(
                    &cfg,
                    &w,
                    s(req, "project").as_deref(),
                    &ctx.cwd,
                )?],
                None => crate::forge::all_workspaces(),
            };
            if spaces.iter().any(|sp| sp.kind != Kind::Workspace) {
                bail!("PRs are tracked for workspaces only");
            }
            data(crate::forge::pr_ls(spaces, req["refresh"].as_bool().unwrap_or(false)).await?)
        }
        // Spike (docs/spikes/terminal.md).
        "term_new" => {
            let cfg = user()?;
            let sp = space::parse_space(
                &cfg,
                req["space"].as_str().unwrap_or(""),
                s(req, "project").as_deref(),
                &ctx.cwd,
            )?;
            if sp.kind == Kind::Workspace && sp.state() != "active" {
                bail!("workspace {} is {}", sp.name, sp.state());
            }
            let size = |k: &str, d: u16| req[k].as_u64().map(|v| v as u16).unwrap_or(d);
            let t = crate::terminal::start(&sp, &ctx.caller, size("cols", 80), size("rows", 24))?;
            data(t.json())
        }
        "term_ls" => data(json!(crate::terminal::list(None)
            .iter()
            .map(|t| t.json())
            .collect::<Vec<_>>())),
        "term_kill" => {
            let id = req["id"].as_str().unwrap_or("");
            let t = crate::terminal::get(id).ok_or_else(|| anyhow!("no terminal {id}"))?;
            t.kill();
            data(format!("killed terminal {id}"))
        }
        "acp_new" => acp_new(host, req, ctx).await,
        "acp_list" => {
            let sp = acp_space(req, ctx)?;
            let mut list = Vec::new();
            for r in sp.records() {
                if r.state != "ended" {
                    list.push(json!({"sessionId": r.id, "cwd": sp.dir, "title": format!("{} {}", sp.label(), r.harness)}));
                }
            }
            data(json!(list))
        }
        "acp_check" => {
            acp_space(req, ctx)?;
            data("ok")
        }
        other => Err(anyhow!("unknown request {other}")),
    }
}

/// The space a `dk acp` target names, or the one around the client's folder.
fn acp_space(req: &Value, ctx: &Ctx) -> Result<Space> {
    let cfg = user()?;
    match s(req, "target") {
        Some(t) if t.starts_with("bot:") => space::parse_space(&cfg, &t, None, &ctx.cwd),
        Some(t) => match space::find_session(&cfg, &t) {
            Ok((sp, _)) => Ok(sp),
            Err(_) => space::parse_space(&cfg, &t, s(req, "project").as_deref(), &ctx.cwd),
        },
        None => space::space_at(&cfg, &ctx.cwd),
    }
}

/// `session/new` from `dk acp`: the target session, the bot's main session, or a new session.
async fn acp_new(host: &Arc<Host>, req: &Value, ctx: &Ctx) -> Result<Reply> {
    let cfg = user()?;
    if let Some(t) = s(req, "target") {
        if !t.starts_with("bot:") {
            if let Ok((_, r)) = space::find_session(&cfg, &t) {
                return data(json!({"id": r.id, "attach": true}));
            }
        }
    }
    let sp = acp_space(req, ctx)?;
    if sp.kind == Kind::Bot && s(req, "target").is_some() {
        let id = host.ensure_main(&sp, &ctx.caller).await?;
        return data(json!({"id": id, "attach": true}));
    }
    let id = host.start_new(&sp, None, &ctx.caller, None).await?;
    data(json!({"id": id, "attach": false}))
}

async fn bot_new(req: &Value, ctx: &Ctx) -> Result<String> {
    let dir = paths::absolute(&ctx.cwd, Path::new(req["path"].as_str().unwrap_or("")));
    let name = req["name"].as_str().unwrap_or("").to_string();
    crate::names::check_name("bot name", &name)?;
    let existed = dir.exists();
    if existed && std::fs::read_dir(&dir)?.next().is_some() {
        bail!("{} exists and is not empty", dir.display());
    }
    let cfg = user()?;
    if inventory::find_bot(&cfg, &name).is_ok() {
        bail!("a bot named {name} is already in the inventory");
    }
    let result: Result<()> = (|| {
        std::fs::create_dir_all(dir.join("memory"))?;
        let mut toml = format!("name = {:?}\n", name);
        if let Some(p) = req["project"].as_str() {
            toml.push_str(&format!("project = {:?}\n", p));
        }
        if let Some(h) = req["harness"].as_str() {
            toml.push_str(&format!("harness = {:?}\n", h));
        }
        std::fs::write(dir.join("bot.toml"), toml)?;
        std::fs::write(dir.join("AGENTS.md"), starter_agents_md(&name))?;
        std::os::unix::fs::symlink("AGENTS.md", dir.join("CLAUDE.md"))?;
        std::fs::write(dir.join(".gitignore"), ".docket/\n")?;
        if !inventory::matches_any(&cfg.bots, &dir) {
            config::add_inventory_entry("bots", &dir)?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        if existed {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    let _ = if p.is_dir() && !p.is_symlink() {
                        std::fs::remove_dir_all(&p)
                    } else {
                        std::fs::remove_file(&p)
                    };
                }
            }
        } else {
            let _ = std::fs::remove_dir_all(&dir);
        }
        return Err(e);
    }
    let bot = config::load_bot(&dir)?;
    let space = space::bot_space(&user()?, &dir, &bot);
    events::emit("bot.added", Some(&space), None, json!({"by": ctx.caller}));
    Ok(format!("created bot {name} in {}", dir.display()))
}

fn starter_agents_md(name: &str) -> String {
    format!(
        "# {name}\n\n\
         This folder is your home: you are the bot {name}, and you run here as a docket bot.\n\n\
         ## Role\n\nDescribe what this bot does, for whom, and what it may do on its own.\n\n\
         ## Memory\n\n\
         `memory/` is yours: keep what you need to remember there, as small Markdown files.\n\
         Several of your sessions may edit `memory/` at the same time, so keep each edit small\n\
         and read a file again right before you change it.\n"
    )
}

/// Every project in the inventory with its repositories, workspaces and live sessions, or why it cannot be read.
fn project_ls() -> Result<Value> {
    let cfg = user()?;
    let mut out = Vec::new();
    for p in inventory::projects(&cfg) {
        let name = p
            .path
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        if !p.available {
            out.push(json!({"name": name, "path": p.path, "status": "missing", "reason": "no docket.toml"}));
            continue;
        }
        let pc = match config::load_project(&p.path) {
            Ok(pc) => pc,
            Err(e) => {
                out.push(json!({"name": name, "path": p.path, "status": "unreadable", "reason": format!("{e:#}")}));
                continue;
            }
        };
        let mut repos: Vec<String> = std::fs::read_dir(pc.repositories_dir(&p.path))
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        let n = e.file_name().to_string_lossy().to_string();
                        n.strip_suffix(".git").map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        repos.sort();
        let spaces = space::project_workspaces(&p.path);
        let sessions: usize = spaces
            .iter()
            .map(|s| s.records().iter().filter(|r| r.state != "ended").count())
            .sum();
        out.push(
            json!({"name": name, "path": p.path, "status": "ok", "repos": repos,
            "workspaces": spaces.len(), "sessions": sessions, "harness": pc.harness}),
        );
    }
    Ok(json!(out))
}

fn bot_ls(host: &Arc<Host>) -> Result<Value> {
    let cfg = user()?;
    let mut out = Vec::new();
    for b in inventory::bots(&cfg) {
        match b.status {
            BotStatus::Ok(c) => {
                let sp = space::bot_space(&cfg, &b.path, &c);
                let main = sp.main_session();
                let (state, activity) = match &main {
                    Some(id) => match sp.record(id) {
                        Ok(r) => (r.state, host.activity(id)),
                        Err(_) => ("missing".into(), "idle".into()),
                    },
                    None => ("none".into(), "idle".into()),
                };
                out.push(json!({"name": c.name, "path": b.path, "project": c.project,
                    "main": main, "state": state, "activity": activity}));
            }
            BotStatus::Unavailable(why) => {
                out.push(json!({"path": b.path, "status": "unavailable", "reason": why}))
            }
            BotStatus::Conflict(paths) => {
                let name = config::load_bot(&b.path)
                    .map(|c| c.name)
                    .unwrap_or_default();
                out.push(
                    json!({"name": name, "path": b.path, "status": "conflict", "reason": paths}),
                )
            }
        }
    }
    Ok(json!(out))
}

async fn bot_rm(host: &Arc<Host>, req: &Value, ctx: &Ctx) -> Result<Reply> {
    let cfg = user()?;
    let name = req["name"].as_str().unwrap_or("").to_string();
    let delete = req["delete"].as_bool().unwrap_or(false);
    let force = req["force"].as_bool().unwrap_or(false);
    let (dir, _) = inventory::find_bot(&cfg, &name)?;
    let by_path = inventory::matched_by_path(&cfg.bots, &dir);
    if !by_path && !delete {
        bail!("bot {name} is matched only by a glob and cannot be removed from the inventory; pass --delete to delete its folder");
    }
    let bot = space::find_bot_space(&cfg, &name)?;
    let own = ctx
        .session
        .as_ref()
        .is_some_and(|id| bot.record_path(id).exists());
    let h = host.clone();
    let caller = ctx.caller.clone();
    let task = tokio::spawn(async move {
        let _l = space::lock(&bot.lock_path(), "the bot").await?;
        for r in bot.records() {
            h.stop(&bot, &r.id).await?;
        }
        let mut failed = Vec::new();
        for r in bot.records() {
            if let Err(e) = h.write_export(&bot, &r.id).await {
                failed.push(format!("export of {}: {e:#}", r.id));
            }
        }
        for hk in events::hooks_for(&bot) {
            if let Err(e) = events::run_hook(&bot, &hk).await {
                failed.push(format!("{e:#}"));
            }
        }
        if !failed.is_empty() && !force {
            bail!(
                "removing bot {} stopped:\n  {}\nrun again with --force to skip",
                bot.name,
                failed.join("\n  ")
            );
        }
        if by_path {
            config::remove_inventory_entry("bots", &bot.dir)?;
        }
        events::emit("bot.removed", Some(&bot), None, json!({"by": caller}));
        if delete {
            std::fs::remove_dir_all(&bot.dir)?;
        }
        Ok::<_, anyhow::Error>(format!(
            "removed bot {}{}",
            bot.name,
            if delete {
                " and deleted its folder"
            } else {
                ""
            }
        ))
    });
    if own {
        data(format!("removing bot {name}; dk serve finishes it"))
    } else {
        data(task.await??)
    }
}

fn session_ls(host: &Arc<Host>, req: &Value, ctx: &Ctx) -> Result<Value> {
    let cfg = user()?;
    let all = req["all"].as_bool().unwrap_or(false);
    let spaces = match req["space"].as_str() {
        Some(sp) => vec![space::parse_space(
            &cfg,
            sp,
            s(req, "project").as_deref(),
            &ctx.cwd,
        )?],
        None => space::all_spaces(&cfg),
    };
    let ids = space::all_session_ids(&cfg);
    let mut out = Vec::new();
    for sp in spaces {
        let list: Vec<Value> = sp
            .records()
            .iter()
            .filter(|r| all || r.state != "ended")
            .map(|r| {
                let mut v = host::session_summary(
                    &sp,
                    r,
                    &host.activity(&r.id),
                    &crate::names::handle(&r.id, &ids),
                );
                with_model(host, &sp, r, &mut v);
                v
            })
            .collect();
        if !list.is_empty() {
            out.push(json!({"space": sp.label(), "sessions": list}));
        }
    }
    Ok(json!(out))
}

/// A session's model (as its agent reports it) and launcher command, from the test drive (docs/feedback.md).
fn with_model(host: &Arc<Host>, sp: &Space, r: &space::SessionRecord, v: &mut Value) {
    v["model"] = host.model(sp, &r.id);
    v["launcher"] = json!(r.launcher.acp);
}

/// A project as a space, to resolve its harness and launchers the way its workspaces do.
fn project_as_space(project: &Path) -> Space {
    Space {
        kind: Kind::Workspace,
        name: String::new(),
        dir: project.to_path_buf(),
        project: Some(project.to_path_buf()),
    }
}

/// `harness_ls`: the harnesses a new session in a space can use, where each launcher comes from, and the default.
fn harness_ls(sp: &Space) -> Result<Value> {
    let cfg = user()?;
    let default = host::resolve_harness(sp, None)?;
    let (own, own_kind, own_file) = match sp.kind {
        Kind::Bot => (
            config::load_bot(&sp.dir)?.launchers,
            "bot",
            sp.dir.join("bot.toml"),
        ),
        Kind::Workspace => match &sp.project {
            Some(p) => (
                config::load_project(p)?.launchers,
                "project",
                p.join("docket.toml"),
            ),
            None => (Default::default(), "project", PathBuf::new()),
        },
    };
    let mut names: Vec<String> = own.keys().cloned().collect();
    names.extend(cfg.launchers.keys().cloned());
    names.extend(["claude".to_string(), "opencode".to_string()]);
    names.push(default.clone());
    names.sort();
    names.dedup();
    let mut list = Vec::new();
    for n in names {
        let (source, file) = if own.contains_key(&n) {
            (own_kind, Some(own_file.clone()))
        } else if cfg.launchers.contains_key(&n) {
            ("user", Some(paths::user_config()))
        } else {
            ("builtin", None)
        };
        match host::resolve_launcher(sp, &n) {
            Ok(l) => list.push(
                json!({"name": n, "source": source, "file": file, "acp": l.acp, "tui": l.tui,
                "default": n == default}),
            ),
            Err(e) => list.push(
                json!({"name": n, "source": "missing", "error": format!("{e:#}"),
                "default": n == default}),
            ),
        }
    }
    Ok(json!({"space": sp.label(), "default": default, "harnesses": list}))
}

/// `project_show`: where a project is configured and what it uses.
async fn project_show(project: &Path) -> Result<Value> {
    let cfg = user()?;
    let pc = config::load_project(project)?;
    let toml_path = project.join("docket.toml");
    let entries: Vec<&String> = cfg
        .projects
        .iter()
        .filter(|e| inventory::matches_any(std::slice::from_ref(*e), project))
        .collect();
    let dir = pc.repositories_dir(project);
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    n.strip_suffix(".git").map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut repos = Vec::new();
    for n in names {
        let bare = dir.join(format!("{n}.git"));
        let remote = crate::git::git(&bare, &["remote", "get-url", "origin"])
            .await
            .ok();
        let rc = pc.repos.get(&n);
        let forge = rc
            .and_then(|r| r.forge.clone())
            .or_else(|| pc.forge.clone())
            .or_else(|| {
                remote
                    .as_deref()
                    .and_then(crate::forge::detect)
                    .map(|f| format!("{f} (from the remote)"))
            });
        repos.push(json!({"name": n, "path": bare, "remote": remote,
            "base": rc.and_then(|r| r.base.clone()), "forge": forge}));
    }
    let name = project
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(json!({
        "name": name,
        "path": project,
        "config": toml_path,
        "config_text": std::fs::read_to_string(&toml_path).unwrap_or_default(),
        "user_config": paths::user_config(),
        "inventory": entries,
        "repositories": dir,
        "repos": repos,
        "forge": pc.forge,
        "workspaces": space::project_workspaces(project).len(),
        "harnesses": harness_ls(&project_as_space(project))?,
    }))
}

/// The replay of a session log, as `session/update` contents.
fn replay(path: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    for e in host::read_log(path) {
        let m = &e["message"];
        match (e["dir"].as_str(), m["method"].as_str()) {
            (Some("out"), Some("session/prompt")) => {
                for b in m["params"]["prompt"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                {
                    out.push(json!({"sessionUpdate": "user_message_chunk", "content": b}));
                }
            }
            (Some("in"), Some("session/update")) => out.push(m["params"]["update"].clone()),
            _ => {}
        }
    }
    out
}

/// `watch`: a snapshot, then every event, and a new snapshot after changes (at most one per 100 ms).
async fn watch(
    host: Arc<Host>,
    mut lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    mut w: tokio::net::unix::OwnedWriteHalf,
) -> Result<()> {
    use tokio::sync::broadcast::error::RecvError;
    let gap = Duration::from_millis(100);
    let mut rx = events::bus().subscribe();
    write_line(
        &mut w,
        &json!({"type": "snapshot", "snapshot": snapshot(&host).await}),
    )
    .await?;
    let mut last = tokio::time::Instant::now();
    let mut dirty = false;
    loop {
        let due = last + gap;
        tokio::select! {
            m = rx.recv() => match m {
                Ok(v) => {
                    if v["type"] == "event" && write_line(&mut w, &v).await.is_err() {
                        break;
                    }
                    dirty = true;
                }
                Err(RecvError::Lagged(_)) => dirty = true,
                Err(RecvError::Closed) => break,
            },
            _ = tokio::time::sleep_until(due), if dirty => {
                dirty = false;
                last = tokio::time::Instant::now();
                let v = json!({"type": "snapshot", "snapshot": snapshot(&host).await});
                if write_line(&mut w, &v).await.is_err() {
                    break;
                }
            }
            l = lines.next_line() => match l {
                Ok(Some(_)) => {}
                _ => break,
            },
        }
    }
    Ok(())
}

/// The sessions of a space that have not ended, as `dk session ls` gives them, with their open request.
async fn space_sessions(host: &Arc<Host>, sp: &space::Space, ids: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    for r in sp.records().iter().filter(|r| r.state != "ended") {
        let mut v = host::session_summary(
            sp,
            r,
            &host.activity(&r.id),
            &crate::names::handle(&r.id, ids),
        );
        v["request"] = host.request_of(&r.id).await;
        with_model(host, sp, r, &mut v);
        out.push(v);
    }
    out
}

/// Spike (docs/spikes/terminal.md): a space's terminals for the snapshot.
fn terminals_of(sp: &Space) -> Vec<Value> {
    crate::terminal::list(Some(&sp.dir))
        .iter()
        .map(|t| json!({"id": t.id, "created": t.created, "by": t.by}))
        .collect()
}

/// Spike (docs/spikes/terminal.md): a client attached to a terminal. It gets `attached`, the recent output and
/// live output as `output` (base64), `reset` when it fell behind (the recent output follows), and `exit`; it sends `input` (text) and `resize`.
async fn term_attach(
    req: Value,
    mut lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    mut w: tokio::net::unix::OwnedWriteHalf,
) -> Result<()> {
    use base64::Engine;
    use tokio::sync::broadcast::error::RecvError;
    let b64 = |d: &[u8]| base64::engine::general_purpose::STANDARD.encode(d);
    let id = req["id"].as_str().unwrap_or("");
    let Some(t) = crate::terminal::get(id) else {
        let msg = format!("no terminal {id}; it ended, or dk serve restarted");
        return write_line(&mut w, &json!({"type": "fatal", "message": msg})).await;
    };
    let (backlog, mut rx, exited) = t.subscribe();
    write_line(&mut w, &json!({"type": "attached", "terminal": t.json()})).await?;
    if !backlog.is_empty() {
        write_line(&mut w, &json!({"type": "output", "data": b64(&backlog)})).await?;
    }
    if let Some(code) = exited {
        return write_line(&mut w, &json!({"type": "exit", "code": code})).await;
    }
    loop {
        tokio::select! {
            c = rx.recv() => match c {
                Ok(crate::terminal::Chunk::Data(d)) => {
                    if write_line(&mut w, &json!({"type": "output", "data": b64(&d)})).await.is_err() {
                        break;
                    }
                }
                Ok(crate::terminal::Chunk::Exit(code)) => {
                    let _ = write_line(&mut w, &json!({"type": "exit", "code": code})).await;
                    break;
                }
                // The client fell behind and missed output: start its screen again from the recent output.
                Err(RecvError::Lagged(_)) => {
                    let (backlog, again, _) = t.subscribe();
                    rx = again;
                    if write_line(&mut w, &json!({"type": "reset"})).await.is_err()
                        || write_line(&mut w, &json!({"type": "output", "data": b64(&backlog)})).await.is_err()
                    {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
            },
            l = lines.next_line() => match l {
                Ok(Some(l)) => {
                    let Ok(m) = serde_json::from_str::<Value>(&l) else { continue };
                    match m["type"].as_str() {
                        Some("input") => {
                            let data = m["data"].as_str().unwrap_or("").as_bytes().to_vec();
                            let t = t.clone();
                            let _ = tokio::task::spawn_blocking(move || t.write(&data)).await;
                        }
                        Some("resize") => {
                            let n = |k: &str| m[k].as_u64().unwrap_or(0).min(u16::MAX as u64) as u16;
                            if n("cols") > 0 && n("rows") > 0 {
                                t.resize(n("cols"), n("rows"));
                            }
                        }
                        _ => {}
                    }
                }
                _ => break,
            },
        }
    }
    Ok(())
}

/// What `watch` sends: every bot and every project with its workspaces, each with its sessions.
async fn snapshot(host: &Arc<Host>) -> Value {
    let cfg = match user() {
        Ok(c) => c,
        Err(e) => return json!({"bots": [], "projects": [], "error": format!("{e:#}")}),
    };
    let ids = space::all_session_ids(&cfg);
    let mut bots = Vec::new();
    for b in inventory::bots(&cfg) {
        bots.push(match b.status {
            BotStatus::Ok(c) => {
                let sp = space::bot_space(&cfg, &b.path, &c);
                json!({"name": c.name, "path": b.path, "project": c.project, "main": sp.main_session(),
                    "status": "ok", "sessions": space_sessions(host, &sp, &ids).await,
                    "terminals": terminals_of(&sp)})
            }
            BotStatus::Unavailable(why) => {
                json!({"path": b.path, "status": "unavailable", "reason": why, "sessions": []})
            }
            BotStatus::Conflict(paths) => {
                let name = config::load_bot(&b.path).map(|c| c.name).unwrap_or_default();
                json!({"name": name, "path": b.path, "status": "conflict", "reason": paths, "sessions": []})
            }
        });
    }
    let mut projects = Vec::new();
    for p in inventory::projects(&cfg) {
        let name = p
            .path
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut list = Vec::new();
        if p.available {
            for s in space::project_workspaces(&p.path) {
                let sessions = space_sessions(host, &s, &ids).await;
                list.push(match s.workspace_toml() {
                    Ok(w) => json!({"slug": w.slug, "title": w.title, "state": w.state,
                        "created_by": w.created_by, "repos": w.repos.keys().collect::<Vec<_>>(),
                        "sessions": sessions,
                        // Spikes: docs/spikes/prs.md and docs/spikes/terminal.md.
                        "prs": crate::forge::read(&s), "terminals": terminals_of(&s)}),
                    Err(_) => json!({"slug": s.name, "state": "unreadable", "sessions": sessions}),
                });
            }
        }
        projects.push(
            json!({"path": p.path, "name": name, "available": p.available, "workspaces": list}),
        );
    }
    json!({"bots": bots, "projects": projects})
}

/// A `dk acp` client attached to one session: replay, then live pushes; prompts, answers and cancel back.
async fn attach(
    host: Arc<Host>,
    req: Value,
    mut lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    mut w: tokio::net::unix::OwnedWriteHalf,
) -> Result<()> {
    let cfg = user()?;
    let (sp, r) = match space::find_session(&cfg, req["id"].as_str().unwrap_or("")) {
        Ok(x) => x,
        Err(e) => {
            write_line(
                &mut w,
                &json!({"type": "fatal", "message": format!("{e:#}")}),
            )
            .await?;
            return Ok(());
        }
    };
    if req["check_space"].as_bool().unwrap_or(false) {
        let ctx = Ctx::from(&req["ctx"]);
        match acp_space(&req, &ctx) {
            Ok(t) if t.dir == sp.dir => {}
            _ => {
                write_line(&mut w, &json!({"type": "fatal", "message": format!("session {} is not in the target space", r.id)})).await?;
                return Ok(());
            }
        }
    }
    let sess = host.sess(&sp, &r.id)?;
    let me = NEXT_CLIENT.fetch_add(1, Ordering::SeqCst);
    let mut rx = sess.bcast.subscribe();
    if req["replay"].as_bool().unwrap_or(true) {
        for u in replay(&sp.log_path(&r.id)) {
            write_line(&mut w, &json!({"type": "update", "update": u})).await?;
        }
    }
    write_line(
        &mut w,
        &json!({"type": "attached", "state": sess.record().await.state}),
    )
    .await?;
    if let Some((rid, method, params)) = sess.open_request().await {
        write_line(
            &mut w,
            &json!({"type": "request", "rid": rid, "method": method, "params": params}),
        )
        .await?;
    }
    let (tx, mut out_rx) = mpsc::unbounded_channel::<Value>();
    loop {
        tokio::select! {
            push = rx.recv() => {
                let v = match push {
                    Ok(Push::Update(u)) => json!({"type": "update", "update": u}),
                    Ok(Push::UserPrompt { origin, blocks }) => {
                        if origin == Some(me) { continue; }
                        json!({"type": "user", "blocks": blocks})
                    }
                    Ok(Push::Request { rid, method, params }) => json!({"type": "request", "rid": rid, "method": method, "params": params}),
                    Ok(Push::Resolved { rid, by, answer }) => json!({"type": "resolved", "rid": rid, "by": by, "answer": answer}),
                    Ok(Push::State(st)) => json!({"type": "state", "state": st}),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                if write_line(&mut w, &v).await.is_err() { break; }
            }
            out = out_rx.recv() => {
                if let Some(v) = out {
                    if write_line(&mut w, &v).await.is_err() { break; }
                }
            }
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
                match m["op"].as_str() {
                    Some("prompt") => {
                        let pid = m["pid"].clone();
                        let (dtx, drx) = tokio::sync::oneshot::channel();
                        let tx = tx.clone();
                        match host.send(&sess, m["blocks"].clone(), Some(me), Some(dtx)).await {
                            Ok(()) => {
                                tokio::spawn(async move {
                                    let v = match drx.await {
                                        Ok(PromptEnd::Stop(s)) => json!({"type": "end", "pid": pid, "stopReason": s}),
                                        Ok(PromptEnd::Error(e)) => json!({"type": "end", "pid": pid, "error": e}),
                                        Err(_) => json!({"type": "end", "pid": pid, "stopReason": "cancelled"}),
                                    };
                                    let _ = tx.send(v);
                                });
                            }
                            Err(e) => { let _ = tx.send(json!({"type": "end", "pid": pid, "error": format!("{e:#}")})); }
                        }
                    }
                    Some("answer") => {
                        let by = m["by"].as_str().unwrap_or("an ACP client").to_string();
                        let _ = host.answer(&sess, &by, m["rid"].as_u64(), Answer::Raw(m["result"].clone())).await;
                    }
                    Some("cancel") => host.cancel(&sess, Some(me)).await,
                    _ => {}
                }
            }
        }
    }
    Ok(())
}
