//! `dk serve`: the Unix socket every other command talks to, one JSON request per line.

use crate::config::{self, UserConfig};
use crate::events;
use crate::host::{self, Answer, Host, PromptEnd, Push};
use crate::icon;
use crate::inventory::{self, BotStatus};
use crate::messages::{Draft, Sender};
use crate::paths;
use crate::people::Asker;
use crate::protocol::{AttachMsg, Ctx, Request, TermMsg};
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

/// Whether a `dk serve` answers on the socket. Connecting is not enough: after one is killed, a process it was just
/// starting can hold its socket open for a moment, with nobody there to answer.
async fn answers(sock: &Path) -> bool {
    let ask = async {
        let Ok(mut s) = UnixStream::connect(sock).await else {
            return false;
        };
        // Not a request, so it is answered with an error and nothing else happens.
        if s.write_all(b"\n").await.is_err() {
            return false;
        }
        let mut lines = BufReader::new(s).lines();
        matches!(lines.next_line().await, Ok(Some(_)))
    };
    // One that is too busy to answer still runs.
    tokio::time::timeout(paths::timeout(10), ask)
        .await
        .unwrap_or(true)
}

/// Run `dk serve` in the foreground.
pub async fn serve() -> Result<()> {
    let sock = paths::socket_path();
    std::fs::create_dir_all(paths::state_dir())?;
    if sock.exists() {
        if answers(&sock).await {
            bail!("dk serve is already running");
        }
        std::fs::remove_file(&sock)?;
    }
    // Before accepting requests: end the setups an earlier dk serve left, and fail their workspaces.
    crate::instance::Recorded::write(crate::instance::current())?;
    workspaces::sweep_setups().await;
    if crate::instance::current().dev.is_some() {
        for dir in crate::instance::abandoned() {
            if !answers(&dir.join("state/dk.sock")).await {
                paths::log(&format!("removing {}: its worktree is gone", dir.display()));
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
    let listener = UnixListener::bind(&sock)?;
    paths::log(&format!(
        "dk serve {} listening on {}",
        env!("CARGO_PKG_VERSION"),
        sock.display()
    ));
    let host = Arc::new(Host::new());
    if let Err(e) = host::link_dk() {
        paths::log(&format!(
            "cannot put dk in {}: {e:#}",
            host::bin_dir().display()
        ));
    }
    for m in config::load_user().iter().flat_map(|c| c.mistakes()) {
        paths::log(&m);
        eprintln!("dk: {m}");
    }
    if let Err(e) = crate::awareness::write_note() {
        paths::log(&format!("cannot write the note for bots: {e}"));
    }
    let waiting = host.sweep();
    let to_wake = crate::groups::recover();
    tokio::spawn(host.clone().deliver_waiting(waiting));
    tokio::spawn(crate::groups::wake_all(host.clone(), to_wake));
    tokio::spawn(host.clone().send_notices());
    tokio::spawn(crate::wakes::run(host.clone()));
    tokio::spawn(crate::machines::run());
    tokio::spawn(crate::prs::run());
    let (stop_tx, mut stop_rx) = mpsc::channel::<()>(1);
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut gone = std::pin::pin!(crate::instance::source_gone());
    loop {
        tokio::select! {
            r = listener.accept() => {
                if let Ok((stream, _)) = r {
                    let host = host.clone();
                    let stop_tx = stop_tx.clone();
                    tokio::spawn(async move {
                        if let Err(e) = connection(host, stream, stop_tx, None).await {
                            paths::log(&format!("connection: {e:#}"));
                        }
                    });
                }
            }
            _ = stop_rx.recv() => break,
            _ = &mut gone => {
                paths::log("the worktree of this development docket is gone");
                break;
            }
            _ = tokio::signal::ctrl_c() => break,
            _ = term.recv() => break,
        }
    }
    host.shutdown().await;
    crate::terminal::kill_all();
    tokio::join!(crate::setup::end_all(), crate::wakes::end_all());
    crate::git::end_all().await;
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

/// One request and its answer. `from` is the link it came over (docs/specs/machines.md).
pub async fn connection(
    host: Arc<Host>,
    stream: UnixStream,
    stop_tx: mpsc::Sender<()>,
    from: Option<crate::machines::From>,
) -> Result<()> {
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();
    let Some(first) = lines.next_line().await? else {
        return Ok(());
    };
    let mut value = serde_json::from_str::<Value>(&first).map_err(|e| anyhow!("not JSON: {e}"));
    // The machine that is meant, beside the request itself.
    let on = value
        .as_mut()
        .ok()
        .and_then(Value::as_object_mut)
        .and_then(|o| o.remove("on"))
        .filter(|v| !v.is_null());
    let op = value
        .as_ref()
        .ok()
        .and_then(|v| v["op"].as_str().map(str::to_string))
        .unwrap_or_default();
    let parsed = value.and_then(Request::parse).and_then(|(ctx, req)| {
        let on = match (on, &from) {
            (None, _) => None,
            (Some(_), Some(_)) => bail!("{} passes no requests on", crate::machines::my_name()),
            (Some(Value::String(m)), None) => Some(m).filter(|m| *m != crate::machines::my_name()),
            (Some(_), None) => bail!("on is the name of a machine"),
        };
        if from.is_some()
            && matches!(
                req,
                Request::Stop
                    | Request::Link { .. }
                    | Request::PersonLs
                    | Request::PersonAdd { .. }
                    | Request::PersonRm { .. }
                    | Request::PersonOwner { .. }
            )
        {
            bail!("another machine cannot do this");
        }
        Ok((ctx, req, on))
    });
    let (mut ctx, req, on) = match parsed {
        Ok(x) => x,
        // A streamed request that does not parse still ends with one result line.
        Err(e) if crate::protocol::RESULT_STREAMING.contains(&op.as_str()) => {
            return write_line(
                &mut w,
                &json!({"type": "result", "ok": false, "error": format!("{e:#}")}),
            )
            .await
        }
        Err(e) => {
            return write_line(&mut w, &json!({"ok": false, "error": format!("{e:#}")})).await
        }
    };
    if ctx.caller.is_empty() {
        ctx.caller = format!("user:{}", crate::people::owner());
    }
    if let Some(machine) = on {
        return crate::machines::route(host, &machine, ctx, req, lines, w).await;
    }
    match &from {
        Some(l) => crate::machines::received(&mut ctx, l),
        None => ctx.sender = None,
    }
    ctx.whom = whom(&host, &ctx).await;
    let req = match req {
        Request::Attach {
            id,
            replay,
            check_space,
            target,
            project,
        } => {
            let check = check_space.then_some((target, project));
            return attach(host, &ctx, &id, replay, check, lines, w).await;
        }
        // What this machine sees of others is not passed on.
        Request::Watch { machines } => {
            return watch(host, &ctx, machines && from.is_none(), lines, w).await
        }
        Request::Link { r#as } => {
            return crate::machines::accept(host, r#as, lines.into_inner(), w).await
        }
        r @ (Request::WsNew { .. }
        | Request::WsAdd { .. }
        | Request::WsSetup { .. }
        | Request::ProjectNew { .. }) => return streamed(host, r, ctx, w).await,
        Request::TermAttach { id } => return term_attach(&id, lines, w).await,
        // `build` beside `data`, so that a client that reads only `data` still finds "pong".
        Request::Ping => {
            return write_line(
                &mut w,
                &json!({"ok": true, "data": "pong", "build": crate::BUILD}),
            )
            .await
        }
        Request::Stop => {
            // `dk` checks this first; this also stops one from before docs/specs/instances.md.
            if let Some(id) = ctx.session.as_deref().filter(|s| !s.is_empty()) {
                let mine = match user() {
                    Ok(cfg) => host.find_session(&cfg, id).await.is_ok(),
                    Err(_) => false,
                };
                if mine {
                    let e = "dk serve stop would end the session it runs in; run it outside docket";
                    return write_line(&mut w, &json!({"ok": false, "error": e})).await;
                }
            }
            write_line(&mut w, &json!({"ok": true, "data": "stopping"})).await?;
            let _ = stop_tx.send(()).await;
            return Ok(());
        }
        other => other,
    };
    let waits = matches!(req, Request::PrWait { .. });
    let handled = tokio::select! {
        r = handle(&host, req, &ctx) => r,
        // Nobody is left to tell what a wait without an end of its own found.
        _ = gone(&mut lines), if waits => return Ok(()),
    };
    let resp = match handled {
        Ok(Reply::Data(d)) => json!({"ok": true, "data": d}),
        Ok(Reply::Exit(d, code)) => json!({"ok": true, "data": d, "exit": code}),
        Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
    };
    write_line(&mut w, &resp).await
}

/// Until the client closes its connection.
async fn gone(lines: &mut tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>) {
    while let Ok(Some(_)) = lines.next_line().await {}
}

enum Reply {
    Data(Value),
    Exit(Value, i32),
}

fn folder_name(dir: &Path) -> String {
    dir.file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn data(v: impl Into<Value>) -> Result<Reply> {
    Ok(Reply::Data(v.into()))
}

fn user() -> Result<UserConfig> {
    config::load_user()
}

/// Whom what is asked is for (docs/specs/identities.md, "By and for"); nobody means everyone.
async fn whom(host: &Arc<Host>, ctx: &Ctx) -> Option<String> {
    if ctx.person.is_some() {
        return ctx.person.clone();
    }
    if let Some(id) = ctx.session.as_deref().filter(|s| !s.is_empty()) {
        let (space, r) = host.find_session(&user().ok()?, id).await.ok()?;
        return host.sess(&space, &r.id).ok()?.whom().await;
    }
    match &ctx.r#for {
        Some(p) => Some(p.clone()).filter(|p| !p.is_empty()),
        None => ctx.caller.strip_prefix("user:").map(str::to_string),
    }
}

async fn handle(host: &Arc<Host>, req: Request, ctx: &Ctx) -> Result<Reply> {
    match req {
        Request::PersonLs => data(crate::people::ls()?),
        Request::PersonAdd { name, key } => data(crate::people::add(&name, key.as_deref())?),
        Request::PersonRm { name } => data(crate::people::rm(&name)?),
        Request::PersonOwner { name } => data(crate::people::set_owner(name.as_deref())?),
        Request::Status => data(json!({
            "pid": std::process::id(),
            "version": env!("CARGO_PKG_VERSION"),
            "build": crate::BUILD,
            "binary": crate::instance::this_binary()?,
            "config": paths::config_dir(),
        })),
        Request::Ping => data("pong"),
        Request::MachineLs => data(crate::machines::ls()),
        Request::MachineAdd { name, ssh, dk } => {
            data(crate::machines::add(&name, &ssh, dk.as_deref())?)
        }
        Request::MachineRm { name } => data(crate::machines::rm(&name)?),
        Request::MachineName { name } => data(crate::machines::name(name.as_deref())?),
        Request::ProjectAdd { path, no_repo } => {
            let dir = paths::absolute(&ctx.cwd, &paths::expand_tilde(&path));
            let added = crate::project::add(&dir, no_repo).await?;
            crate::prs::project_added(&dir);
            data(added)
        }
        Request::RepoAdd {
            sources,
            name,
            project,
        } => {
            let p = inventory::resolve_project(&user()?, project.as_deref(), &ctx.cwd)?;
            let (text, failed) =
                crate::project::repo_add(&p, &sources, name.as_deref(), &ctx.cwd).await?;
            Ok(Reply::Exit(json!(text), if failed { 1 } else { 0 }))
        }
        Request::RepoClone { repos, project } => {
            let p = inventory::resolve_project(&user()?, project.as_deref(), &ctx.cwd)?;
            let (text, failed) = crate::project::repo_clone(&p, &repos).await?;
            Ok(Reply::Exit(json!(text), if failed { 1 } else { 0 }))
        }
        Request::WsShow { slug, project } => data(workspaces::ws_show(
            &space::find_workspace_to_show(&user()?, &slug, project.as_deref(), &ctx.cwd)?,
        )?),
        Request::WsLs { project, r#for } => {
            let cfg = user()?;
            let projects = match project {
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
            data(workspaces::ws_ls(&projects, r#for.as_deref()))
        }
        Request::WsRm {
            slug,
            path,
            project,
            force,
            theirs,
        } => {
            let cfg = user()?;
            match (slug, path) {
                (Some(slug), None) => {
                    let p = inventory::resolve_project(&cfg, project.as_deref(), &ctx.cwd)?;
                    match space::find_workspace(&p, &slug) {
                        Ok(space) => rm_space(host.clone(), ctx, space, force, theirs).await,
                        Err(e) => {
                            // A folder a creation stopped in step 2 left, in any of the workspace folders.
                            let leftovers: Vec<PathBuf> = space::workspace_folders(&p)
                                .iter()
                                .map(|f| f.join(&slug))
                                .filter(|d| d.exists())
                                .collect();
                            if leftovers.is_empty() {
                                return Err(e);
                            }
                            let mut msgs = Vec::new();
                            for d in leftovers {
                                msgs.push(workspaces::rm_leftover(&p, &d).await?);
                            }
                            data(msgs.join("\n"))
                        }
                    }
                }
                (None, Some(path)) => {
                    let dir = paths::absolute(&ctx.cwd, &paths::expand_tilde(&path));
                    let dir = std::fs::canonicalize(&dir)
                        .map_err(|_| anyhow!("{} is not a workspace", dir.display()))?;
                    if let Some(why) = space::outside_workspace(&dir) {
                        bail!(why);
                    }
                    if let Ok(w) = space::read_workspace(&dir) {
                        let space = space::workspace_at(&dir, &w.project);
                        return rm_space(host.clone(), ctx, space, force, theirs).await;
                    }
                    // A leftover folder: of the named project, the one around, or the one whose workspace folder
                    // holds it.
                    let mut candidates = Vec::new();
                    if let Ok(p) = inventory::resolve_project(&cfg, project.as_deref(), &ctx.cwd) {
                        candidates.push(p);
                    }
                    if project.is_none() {
                        candidates.extend(inventory::projects(&cfg).into_iter().map(|p| p.path));
                    }
                    let parent = dir.parent().map(Path::to_path_buf).unwrap_or_default();
                    let owner = candidates.into_iter().find(|p| {
                        space::workspace_folders(p)
                            .iter()
                            .any(|f| space::same_path(f, &parent))
                    });
                    match owner {
                        Some(p) => data(workspaces::rm_leftover(&p, &dir).await?),
                        None => bail!("{} is not a workspace", dir.display()),
                    }
                }
                _ => bail!("name a workspace by slug or path"),
            }
        }
        Request::BotNew {
            name,
            role,
            r#in,
            project,
            harness,
            color,
            text,
            image,
        } => {
            let icon = icon::Change {
                color,
                text,
                image,
                clear: Vec::new(),
            };
            data(bot_new(
                &name,
                role.as_deref(),
                r#in.as_deref(),
                project,
                harness,
                icon,
                ctx,
            )?)
        }
        Request::IconShow { space } => {
            let sp = icon_space(&space, ctx)?;
            let (owner, icon) = icon_of(&sp)?;
            data(icon::show(&sp.dir, owner, &sp.name, icon.as_ref()))
        }
        Request::IconRead { space } => {
            let sp = icon_space(&space, ctx)?;
            let (owner, icon) = icon_of(&sp)?;
            data(icon::read(&sp.dir, owner, icon.as_ref())?)
        }
        Request::IconSet {
            space,
            color,
            text,
            image,
            clear,
        } => {
            let change = icon::Change {
                color,
                text,
                image,
                clear,
            };
            let sp = icon_space(&space, ctx)?;
            data(icon_set(&sp, change, ctx).await?)
        }
        Request::BotAdd { path } => {
            let dir = paths::absolute(&ctx.cwd, Path::new(&path));
            crate::instance::check_inside(&dir)?;
            let b = config::load_bot(&dir)?;
            crate::names::check_name("bot name", &b.name)?;
            let cfg = user()?;
            if inventory::matches_any(&cfg.bots, &dir) {
                return data(format!("{} is already in the inventory", dir.display()));
            }
            config::add_inventory_entry("bots", &dir)?;
            let space = space::bot_space(&user()?, &dir, &b);
            events::emit_for(
                ctx.whom.clone(),
                "bot.added",
                Some(&space),
                None,
                json!({"by": ctx.caller}),
            );
            data(format!("added bot {} ({})", b.name, dir.display()))
        }
        Request::BotLs => data(bot_ls(host)?),
        Request::ProjectLs => data(project_ls()?),
        Request::BotRm {
            name,
            delete,
            force,
        } => bot_rm(host, name, delete, force, ctx).await,
        Request::BotStart {
            name,
            prompt,
            reply_to,
            follow,
        } => {
            let bot = space::find_bot_space(&user()?, &name)?;
            let prompt = prompt_draft(host, ctx, prompt, reply_to, follow).await?;
            if let Some(d) = &prompt {
                not_itself(&d.sender, &bot, None)?;
            }
            data(host.bot_start(&bot, &ctx.asker(), prompt).await?)
        }
        Request::BotClear { name } => {
            let bot = space::find_bot_space(&user()?, &name)?;
            data(host.bot_clear(&bot, &ctx.asker()).await?)
        }
        Request::SessionNew {
            space,
            project,
            harness,
            fork,
            prompt,
            reply_to,
            follow,
        } => {
            let cfg = user()?;
            let sp = space::parse_space(&cfg, &space, project.as_deref(), &ctx.cwd)?;
            let prompt = prompt_draft(host, ctx, prompt, reply_to, follow).await?;
            let id = match fork {
                Some(f) => {
                    if harness.is_some() {
                        bail!(
                            "--harness does not go with --fork: a fork keeps the source's harness"
                        );
                    }
                    let (fs, fr) = host.find_session(&cfg, &f).await?;
                    if fs.dir != sp.dir {
                        bail!("session {f} is not in {}", sp.label());
                    }
                    host.fork(&sp, &fr.id, &ctx.asker()).await?
                }
                None => {
                    host.start_new(&sp, harness.as_deref(), &ctx.asker())
                        .await?
                }
            };
            if let Some(d) = prompt {
                host.message_session(&sp, &id, &d).await?;
            }
            data(id)
        }
        Request::SessionLs {
            space,
            project,
            all,
            r#for,
        } => data(session_ls(host, space, project, all, r#for, ctx).await?),
        Request::SessionShow { id } => data(session_show(host, &id, ctx).await?),
        Request::SessionRead { id, all } => {
            let (sp, r) = host.find_session(&user()?, &id).await?;
            let mut text = host::render_log(&host::read_log(&sp.log_path(&r.id)), all);
            let sess = host.sess(&sp, &r.id)?;
            if let Some((_, m, p)) = sess.open_request().await {
                text.push_str(&host::render_request(&m, &p));
            }
            data(text)
        }
        Request::Send {
            to,
            text,
            reply_to,
            follow,
        } => {
            if let Some(group) = to.strip_prefix("group:") {
                if reply_to.is_some() || follow {
                    bail!("--reply-to and --follow do not work with a group; mention who should answer");
                }
                return data(crate::groups::post(host, ctx, group, text).await?);
            }
            let draft = draft(host, ctx, text, reply_to, follow).await?;
            match address(host, &to).await? {
                Address::Session(sp, r) => {
                    not_itself(&draft.sender, &sp, Some(&r.id))?;
                    host.message_session(&sp, &r.id, &draft).await?;
                    data(json!({"id": r.id}))
                }
                Address::Bot(bot) => {
                    not_itself(&draft.sender, &bot, None)?;
                    data(match host.message_bot(&bot, &ctx.asker(), &draft).await? {
                        Ok(id) => json!({"id": id}),
                        Err(e) => {
                            json!({"id": null, "queued": bot.label(), "reason": format!("{e:#}")})
                        }
                    })
                }
            }
        }
        Request::GroupNew { name, members } => {
            data(crate::groups::new(host, ctx, &name, members).await?)
        }
        Request::GroupLs { all } => data(crate::groups::ls(all)?),
        Request::GroupShow { name } => data(crate::groups::show(host, &name)?),
        Request::GroupRead { name, since } => data(crate::groups::read(&name, since)?),
        Request::GroupWakes { name, text } => {
            data(crate::groups::wakes(host, ctx, &name, &text).await?)
        }
        Request::GroupAdd { name, members } => data(crate::groups::add(&name, members)?),
        Request::GroupDrop { name, members } => {
            data(crate::groups::drop(host, ctx, &name, members).await?)
        }
        Request::GroupClose { name, theirs } => {
            if !theirs {
                not_theirs(ctx, &name, crate::groups::whom(&name)?.as_deref(), "closes")?;
            }
            crate::groups::close(host, ctx, &name).await?;
            data(format!("closed group:{name}"))
        }
        Request::GroupReopen { name } => {
            crate::groups::reopen(&name)?;
            data(format!("reopened group:{name}"))
        }
        Request::GroupRm { name, theirs } => {
            if !theirs {
                not_theirs(
                    ctx,
                    &name,
                    crate::groups::whom(&name)?.as_deref(),
                    "deletes",
                )?;
            }
            crate::groups::rm(host, ctx, &name).await?;
            data(format!("deleted group:{name}"))
        }
        Request::Wake {
            r#in,
            at,
            after,
            text,
        } => data(crate::wakes::add(host, ctx, r#in, at, after, text).await?),
        Request::WakeLs => data(crate::wakes::ls(host, ctx).await?),
        Request::WakeRm { id } => {
            crate::wakes::rm(host, ctx, &id).await?;
            data(format!("removed wake-up {id}"))
        }
        Request::SessionWait { id, timeout } => {
            let (sp, r) = host.find_session(&user()?, &id).await?;
            let sess = host.sess(&sp, &r.id)?;
            let code = host.wait(&sess, timeout).await;
            let what = match code {
                0 => "turn ended",
                2 => "waiting for an answer",
                3 => "timed out",
                _ => "session not running",
            };
            Ok(Reply::Exit(json!(what), code))
        }
        Request::SessionAnswer { id, rid, answer } => {
            let (sp, r) = host.find_session(&user()?, &id).await?;
            let sess = host.sess(&sp, &r.id)?;
            host.answer(&sess, &ctx.caller, rid, Answer::Text(answer))
                .await?;
            data("answered")
        }
        Request::SessionStop { id, theirs } => {
            let (sp, r) = host.find_session(&user()?, &id).await?;
            if !theirs {
                not_theirs(ctx, &host::handle_of(&r.id), r.whom.as_deref(), "stops")?;
            }
            host.stop(&sp, &r.id).await?;
            data(format!("stopped {}", host::handle_of(&r.id)))
        }
        Request::SessionOpen { id } => {
            let (sp, r) = host.find_session(&user()?, &id).await?;
            data(host.handover(&sp, &r.id).await?)
        }
        Request::SessionExport { id } => {
            let (sp, r) = host.find_session(&user()?, &id).await?;
            data(host.export(&sp, &r.id).await?)
        }
        Request::Notify { text, to } => {
            let cfg = user()?;
            let whom = match to.as_deref() {
                None => ctx.whom.clone(),
                Some("all") => None,
                Some(p) if crate::people::known(p) => Some(p.to_string()),
                Some(p) => bail!("no person {p} on {}", crate::machines::my_name()),
            };
            let sp = ctx.dir.as_ref().and_then(|d| space::space_at(&cfg, d).ok());
            let rec = match (&sp, &ctx.session) {
                (Some(sp), Some(id)) => sp.record(id).ok(),
                _ => None,
            };
            events::emit_for(
                whom,
                "notify",
                sp.as_ref(),
                rec.as_ref(),
                json!({"text": text, "from": ctx.caller}),
            );
            data("notified")
        }
        // From the test drive (docs/feedback.md).
        Request::HarnessLs {
            space,
            project,
            user: only_user,
        } => {
            if only_user {
                if space.is_some() || project.is_some() {
                    bail!("--user does not go with a space or a project");
                }
                return data(harness_ls(None)?);
            }
            let cfg = user()?;
            let sp = match space {
                Some(sp) => space::parse_space(&cfg, &sp, project.as_deref(), &ctx.cwd)?,
                None => space::project_space(&inventory::resolve_project(
                    &cfg,
                    project.as_deref(),
                    &ctx.cwd,
                )?),
            };
            data(harness_ls(Some(&sp))?)
        }
        Request::ProjectShow { project } => {
            let p = inventory::resolve_project(&user()?, project.as_deref(), &ctx.cwd)?;
            data(project_show(&p).await?)
        }
        Request::PrLs {
            workspace,
            project,
            refresh,
        } => {
            let cfg = user()?;
            let spaces = match workspace {
                Some(w) => vec![space::parse_space(&cfg, &w, project.as_deref(), &ctx.cwd)?],
                None => {
                    let of = project
                        .map(|p| inventory::resolve_project(&cfg, Some(&p), &ctx.cwd))
                        .transpose()?;
                    let mut all = crate::prs::active_workspaces(&cfg);
                    all.retain(|sp| of.is_none() || sp.project == of);
                    all
                }
            };
            if spaces.iter().any(|sp| sp.kind != Kind::Workspace) {
                bail!("only workspaces have PRs");
            }
            data(crate::prs::ls(spaces, refresh).await?)
        }
        Request::PrWait { target, project } => {
            let cfg = user()?;
            let here = || space::space_at(&cfg, &ctx.cwd);
            let sp = match &target {
                Some(t) if crate::forge::pr_url(t).is_some() => here().ok(),
                Some(t) if t.contains("://") => bail!("{t} is not a PR URL"),
                Some(w) => Some(space::parse_space(&cfg, w, project.as_deref(), &ctx.cwd)?),
                None => Some(here()?),
            };
            let is_url = target.as_deref().is_some_and(|t| t.contains("://"));
            let sp = match sp {
                Some(sp) if sp.kind == Kind::Workspace => Some(sp),
                Some(sp) if !is_url => bail!("{} is not a workspace", sp.label()),
                _ => None,
            };
            let (code, prs) = crate::prs::wait(&cfg, target.as_deref(), sp).await?;
            Ok(Reply::Exit(json!(prs), code))
        }
        // Spike (docs/spikes/terminal.md).
        Request::TermNew {
            space,
            project,
            cols,
            rows,
        } => {
            let cfg = user()?;
            let sp = space::parse_space(&cfg, &space, project.as_deref(), &ctx.cwd)?;
            if sp.kind == Kind::Workspace && !host::starts_in(&sp.state()) {
                bail!("workspace {} is {}", sp.name, sp.state());
            }
            let t =
                crate::terminal::start(&sp, &ctx.asker(), cols.unwrap_or(80), rows.unwrap_or(24))?;
            data(t.json())
        }
        Request::TermLs => data(json!(crate::terminal::list(None)
            .iter()
            .map(|t| t.json())
            .collect::<Vec<_>>())),
        Request::TermKill { id } => {
            let t = crate::terminal::get(&id).ok_or_else(|| anyhow!("no terminal {id}"))?;
            t.kill();
            data(format!("killed terminal {id}"))
        }
        Request::AcpNew { target, project } => acp_new(host, target, project, ctx).await,
        Request::AcpList { target, project } => {
            let sp = acp_space(host, target.as_deref(), project.as_deref(), ctx).await?;
            let mut list = Vec::new();
            for r in sp.records() {
                if r.state != "ended" {
                    list.push(json!({"sessionId": r.id, "cwd": sp.dir, "title": format!("{} {}", sp.label(), r.harness)}));
                }
            }
            data(json!(list))
        }
        Request::AcpCheck { target, project } => {
            acp_space(host, target.as_deref(), project.as_deref(), ctx).await?;
            data("ok")
        }
        Request::Stop
        | Request::Attach { .. }
        | Request::Watch { .. }
        | Request::Link { .. }
        | Request::TermAttach { .. }
        | Request::WsNew { .. }
        | Request::WsAdd { .. }
        | Request::WsSetup { .. }
        | Request::ProjectNew { .. } => {
            unreachable!("connection handles the streaming requests and stop")
        }
    }
}

/// `dk ws rm` of a workspace: in its own task, so it completes when the caller goes away; a session deleting its own
/// workspace gets its answer at once.
/// A guard against a mistake, not against a person (docs/specs/identities.md, "Whose workspace"): what is for somebody
/// else is ended only with `--theirs`.
fn not_theirs(ctx: &Ctx, what: &str, whom: Option<&str>, does: &str) -> Result<()> {
    match whom {
        Some(p)
            if ctx.whom.as_deref() != Some(p)
                && crate::people::shared()
                && crate::people::known(p) =>
        {
            bail!("{what} is {p}'s; --theirs {does} it anyway")
        }
        _ => Ok(()),
    }
}

async fn rm_space(
    host: Arc<Host>,
    ctx: &Ctx,
    space: Space,
    force: bool,
    theirs: bool,
) -> Result<Reply> {
    if !theirs {
        not_theirs(ctx, &space.name, space.whom().as_deref(), "deletes")?;
    }
    let expected = space.workspace_toml().ok().map(|w| w.id);
    let own = ctx
        .session
        .as_ref()
        .is_some_and(|id| space.record_path(id).exists());
    let caller = ctx.caller.clone();
    let label = space.name.clone();
    let name = space.name.clone();
    let sp = space.clone();
    let task = tokio::spawn(async move {
        let r = workspaces::ws_rm(host, sp, expected, force, caller.clone()).await;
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
        data(format!("deleting workspace {name}; dk serve finishes it"))
    } else {
        data(task.await??)
    }
}

/// `ws_new`, `ws_add`, `ws_setup` and `project_new`: `out` lines as they come, then one `result` line. The work runs in its own
/// task, so it completes when the caller goes away.
async fn streamed(
    host: Arc<Host>,
    req: Request,
    ctx: Ctx,
    mut w: tokio::net::unix::OwnedWriteHalf,
) -> Result<()> {
    let _ = host;
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let mut task = tokio::spawn(async move { run_streamed(req, &ctx, tx).await });
    let mut listening = true;
    let res = loop {
        tokio::select! {
            Some(t) = rx.recv() => {
                if listening && write_line(&mut w, &json!({"type": "out", "text": t})).await.is_err() {
                    listening = false;
                }
            }
            r = &mut task => break r,
        }
    };
    while let Ok(t) = rx.try_recv() {
        if listening
            && write_line(&mut w, &json!({"type": "out", "text": t}))
                .await
                .is_err()
        {
            listening = false;
        }
    }
    let line = match res {
        Ok(Ok(v)) => json!({"type": "result", "ok": true, "data": v}),
        Ok(Err(e)) => json!({"type": "result", "ok": false, "error": format!("{e:#}")}),
        Err(e) => json!({"type": "result", "ok": false, "error": format!("{e}")}),
    };
    if listening {
        let _ = write_line(&mut w, &line).await;
    }
    Ok(())
}

async fn run_streamed(req: Request, ctx: &Ctx, out: crate::setup::Out) -> Result<Value> {
    match req {
        Request::WsNew {
            slug,
            repos,
            branch,
            pr,
            new_branch,
            base,
            project,
            title,
            r#ref,
            no_wait,
        } => {
            let p = inventory::resolve_project(&user()?, project.as_deref(), &ctx.cwd)?;
            let args = workspaces::NewArgs {
                slug,
                repos,
                branch,
                pr,
                new_branch,
                base,
                title,
                ref_: r#ref,
                no_wait,
            };
            workspaces::ws_new(&p, args, &ctx.asker(), out).await
        }
        Request::WsAdd {
            slug,
            repos,
            project,
            no_wait,
        } => {
            let p = inventory::resolve_project(&user()?, project.as_deref(), &ctx.cwd)?;
            workspaces::ws_add(&p, &slug, &repos, no_wait, &ctx.caller, out).await
        }
        Request::WsSetup {
            slug,
            project,
            no_wait,
        } => {
            let p = inventory::resolve_project(&user()?, project.as_deref(), &ctx.cwd)?;
            workspaces::ws_setup(&p, &slug, no_wait, &ctx.caller, out).await
        }
        Request::ProjectNew {
            name,
            sources,
            r#in,
            harness,
        } => {
            crate::project::new(
                &name,
                &sources,
                r#in.as_deref(),
                harness.as_deref(),
                &ctx.cwd,
                out,
            )
            .await
        }
        _ => bail!("not a streamed request"),
    }
}

/// The space a `dk acp` target names, or the one around the client's folder.
async fn acp_space(
    host: &Arc<Host>,
    target: Option<&str>,
    project: Option<&str>,
    ctx: &Ctx,
) -> Result<Space> {
    let cfg = user()?;
    match target {
        Some(t) if t.starts_with("bot:") || t.starts_with("project:") => {
            space::parse_space(&cfg, t, None, &ctx.cwd)
        }
        Some(t) => match host.find_session(&cfg, t).await {
            Ok((sp, _)) => Ok(sp),
            Err(_) => space::parse_space(&cfg, t, project, &ctx.cwd),
        },
        None => space::space_at(&cfg, &ctx.cwd),
    }
}

/// Where a message can go (docs/specs/messages.md, "Terms"). A later kind of address is one more arm.
enum Address {
    Session(Space, Box<space::SessionRecord>),
    Bot(Space),
}

async fn address(host: &Arc<Host>, a: &str) -> Result<Address> {
    let cfg = user()?;
    let none = || anyhow!("no session or bot {a}");
    if a.starts_with("group:") {
        bail!("{a} is a group, which cannot be replied to; post there yourself");
    }
    if let Some(name) = a.strip_prefix("bot:") {
        return match space::find_bot_space(&cfg, name) {
            Ok(b) => Ok(Address::Bot(b)),
            // An unavailable bot, or one in conflict, says why.
            Err(e) if e.to_string().starts_with("no bot named") => Err(none()),
            Err(e) => Err(e),
        };
    }
    if a.is_empty() || !a.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(none());
    }
    match host.find_session(&cfg, a).await {
        Ok((sp, r)) => Ok(Address::Session(sp, Box::new(r))),
        Err(e) if e.to_string().starts_with("no session") => Err(none()),
        Err(e) => Err(e),
    }
}

/// A message from the caller: its sender from `DOCKET_SESSION`, and its reply address, checked and written in full.
async fn draft(
    host: &Arc<Host>,
    ctx: &Ctx,
    text: String,
    reply_to: Option<String>,
    follow: bool,
) -> Result<Draft> {
    if text.trim().is_empty() {
        bail!("nothing to send");
    }
    if ctx.machine.is_some() && (reply_to.is_some() || follow) {
        bail!("--reply-to and --follow do not work across machines yet");
    }
    let sender = if let (Some(m), Some(s)) = (&ctx.machine, &ctx.sender) {
        Sender::Remote {
            address: format!("{}@{m}", s.address),
            who: format!("{} on machine {m}", s.who),
        }
    } else {
        match ctx.session.as_deref().filter(|s| !s.is_empty()) {
            None => Sender::Person(match ctx.caller.starts_with("user:") {
                true => ctx.caller.clone(),
                false => format!("user:{}", crate::people::owner()),
            }),
            Some(id) => match host.find_session(&user()?, id).await {
                Ok((space, record)) if record.id == id => Sender::Session {
                    main: space.main_session().as_deref() == Some(id),
                    space,
                    record: Box::new(record),
                },
                _ => bail!("DOCKET_SESSION names no session: {id}"),
            },
        }
    };
    if follow {
        match &sender {
            Sender::Session { record, main, .. } => {
                // A bot's next main session gets the notices; nobody gets those of a thread.
                if !main && crate::messages::refuses(&record.state) {
                    bail!(
                        "session {} is {} and cannot take notices",
                        host::handle_of(&record.id),
                        record.state
                    );
                }
            }
            _ => bail!("--follow needs a session to tell; run it in one"),
        }
    }
    let reply_to = match reply_to {
        None => None,
        Some(a) => Some(
            match address(host, &crate::machines::local_address(&a, "--reply-to")?).await? {
                Address::Bot(b) => b.label(),
                Address::Session(_, r) if crate::messages::refuses(&r.state) => bail!(
                    "session {} is {} and cannot take the reply",
                    host::handle_of(&r.id),
                    r.state
                ),
                Address::Session(_, r) => r.id,
            },
        ),
    };
    Ok(Draft {
        sender,
        text,
        reply_to,
        follow,
        whom: ctx.whom.clone(),
    })
}

/// The message in `--prompt`, checked before anything is started.
async fn prompt_draft(
    host: &Arc<Host>,
    ctx: &Ctx,
    prompt: Option<String>,
    reply_to: Option<String>,
    follow: bool,
) -> Result<Option<Draft>> {
    match (prompt, reply_to) {
        (Some(p), r) => Ok(Some(draft(host, ctx, p, r, follow).await?)),
        (None, _) if follow => bail!("--follow needs --prompt"),
        (None, Some(_)) => bail!("--reply-to needs --prompt"),
        (None, None) => Ok(None),
    }
}

/// Refuse a message to the calling session itself: `id` in `space`, or the bot's main session.
fn not_itself(sender: &Sender, space: &Space, id: Option<&str>) -> Result<()> {
    if let Sender::Session { record, .. } = sender {
        let to = id.map(str::to_string).or_else(|| space.main_session());
        if to.as_deref() == Some(record.id.as_str()) {
            bail!("that is this session");
        }
    }
    Ok(())
}

/// `session/new` from `dk acp`: the target session, the bot's main session, or a new session.
async fn acp_new(
    host: &Arc<Host>,
    target: Option<String>,
    project: Option<String>,
    ctx: &Ctx,
) -> Result<Reply> {
    let cfg = user()?;
    if let Some(t) = &target {
        if !t.starts_with("bot:") && !t.starts_with("project:") {
            if let Ok((_, r)) = host.find_session(&cfg, t).await {
                return data(json!({"id": r.id, "attach": true}));
            }
        }
    }
    let sp = acp_space(host, target.as_deref(), project.as_deref(), ctx).await?;
    if sp.kind == Kind::Bot && target.is_some() {
        let id = host.ensure_main(&sp, &ctx.asker()).await?;
        return data(json!({"id": id, "attach": true}));
    }
    let id = host.start_new(&sp, None, &ctx.asker()).await?;
    data(json!({"id": id, "attach": false}))
}

/// `dk bot new` (docs/specs/onboarding.md): all of it or nothing.
fn bot_new(
    typed: &str,
    role: Option<&str>,
    parent: Option<&str>,
    project: Option<String>,
    harness: Option<String>,
    icon: icon::Change,
    ctx: &Ctx,
) -> Result<Value> {
    let name = crate::names::make_name("bot name", typed)?;
    let role = role.map(without_blank_ends).filter(|r| !r.is_empty());
    let _one = crate::project::making();
    let cfg = user()?;
    let dir = crate::project::new_dir(&cfg, config::NewIn::Bots, parent, &name, &ctx.cwd)?;
    if inventory::find_bot(&cfg, &name).is_ok() {
        bail!("a bot named {name} is already in the inventory");
    }
    if !config::is_missing_or_empty(&dir) {
        let more = if dir.join("bot.toml").is_file() {
            format!("; dk bot add {} adds the bot in it", dir.display())
        } else {
            String::new()
        };
        bail!("{} exists and is not empty{more}", dir.display());
    }
    let icon = icon::check(&dir, icon::Owner::Bot, icon, &ctx.cwd)?;
    let made = crate::project::NewFolder::make(&dir)?;
    let dir = made.dir.clone();
    let result: Result<()> = (|| {
        std::fs::create_dir_all(dir.join("memory"))?;
        let mut toml = format!("name = {:?}\n", name);
        if let Some(p) = &project {
            toml.push_str(&format!("project = {:?}\n", p));
        }
        if let Some(h) = &harness {
            toml.push_str(&format!("harness = {:?}\n", h));
        }
        icon::write(&dir, "bot.toml", &toml, None, &icon)?;
        std::fs::write(dir.join("AGENTS.md"), starter_agents_md(&name, role))?;
        std::os::unix::fs::symlink("AGENTS.md", dir.join("CLAUDE.md"))?;
        std::fs::write(dir.join(".gitignore"), ".docket/\n")?;
        if !inventory::matches_any(&cfg.bots, &dir) {
            config::add_inventory_entry("bots", &dir)?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        made.undo();
        return Err(e);
    }
    let bot = config::load_bot(&dir)?;
    let space = space::bot_space(&user()?, &dir, &bot);
    events::emit_for(
        ctx.whom.clone(),
        "bot.added",
        Some(&space),
        None,
        json!({"by": ctx.caller}),
    );
    let mut message = format!("created bot {name} in {}", dir.display());
    if role.is_none() {
        message.push_str(&format!(
            "\n{name} has no role yet; write it in {}",
            dir.join("AGENTS.md").display()
        ));
    }
    message.push_str(&format!("\nstart it with dk bot start {name}"));
    Ok(json!({"name": name, "path": dir, "message": message}))
}

/// Text without its leading and trailing blank lines; the first line keeps its indentation.
fn without_blank_ends(s: &str) -> &str {
    let s = s.trim_end();
    let start = s.len() - s.trim_start().len();
    &s[s[..start].rfind('\n').map_or(0, |i| i + 1)..]
}

/// The bot or project an icon request names.
fn icon_space(space: &str, ctx: &Ctx) -> Result<Space> {
    if !space.starts_with("bot:") && !space.starts_with("project:") {
        bail!("icons are for bots and projects: name bot:<name> or project:<name|path>");
    }
    space::parse_space(&user()?, space, None, &ctx.cwd)
}

/// A bot's or project's `icon` setting; none for a project whose `docket.toml` cannot be read.
fn icon_of(sp: &Space) -> Result<(icon::Owner, Option<toml::Value>)> {
    Ok(match sp.kind {
        Kind::Bot => (icon::Owner::Bot, config::load_bot(&sp.dir)?.icon),
        _ => (
            icon::Owner::Project,
            config::load_project(&sp.dir).ok().and_then(|p| p.icon),
        ),
    })
}

/// `icon_set`: check, then write under the space's lock; what `icon_show` gives afterwards.
async fn icon_set(sp: &Space, change: icon::Change, ctx: &Ctx) -> Result<Value> {
    let _l = host::lock_space(sp).await?;
    let (owner, file) = match sp.kind {
        Kind::Bot => (icon::Owner::Bot, "bot.toml"),
        _ => (icon::Owner::Project, "docket.toml"),
    };
    let text = std::fs::read_to_string(sp.dir.join(file))?;
    let current = match owner {
        icon::Owner::Bot => config::load_bot(&sp.dir)?.icon,
        icon::Owner::Project => config::load_project(&sp.dir)?.icon,
    };
    let change = icon::check(&sp.dir, owner, change, &ctx.cwd)?;
    icon::write(&sp.dir, file, &text, current.as_ref(), &change)?;
    events::changed();
    let (_, icon) = icon_of(sp)?;
    Ok(icon::show(&sp.dir, owner, &sp.name, icon.as_ref()))
}

fn starter_agents_md(name: &str, role: Option<&str>) -> String {
    let role =
        role.unwrap_or("Describe what this bot does, for whom, and what it may do on its own.");
    format!(
        "# {name}\n\n\
         This folder is your home: you are the bot {name}, and you run here as a docket bot.\n\n\
         ## Role\n\n{role}\n\n\
         ## Memory\n\n\
         `memory/` is yours: keep what you need to remember there, as small Markdown files.\n\
         Several of your sessions may edit `memory/` at the same time, so keep each edit small\n\
         and read a file again right before you change it.\n\n\
         ## docket\n\n\
         `dk` is the CLI of docket, which you use to create workspaces, start agents and send messages.\n\
         `dk --help` lists its commands, and the `dk` skill explains them where it is installed.\n"
    )
}

/// Every project in the inventory with its repositories, workspaces and live sessions, or why it cannot be read.
fn project_ls() -> Result<Value> {
    let cfg = user()?;
    let mut out = Vec::new();
    for p in inventory::projects(&cfg) {
        let name = folder_name(&p.path);
        if let Some(why) = &p.outside {
            out.push(json!({"name": name, "path": p.path, "status": "unreadable", "reason": why}));
            continue;
        }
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
        let repos: Vec<Value> = pc
            .repos
            .keys()
            .map(|n| json!({"name": n, "cloned": pc.is_cloned(&p.path, n)}))
            .collect();
        let spaces = space::project_workspaces(&p.path);
        // The project's own sessions count with its workspaces' (docs/specs/project-sessions.md).
        let sessions: usize = spaces
            .iter()
            .chain(std::iter::once(&space::project_space(&p.path)))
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

async fn bot_rm(
    host: &Arc<Host>,
    name: String,
    delete: bool,
    force: bool,
    ctx: &Ctx,
) -> Result<Reply> {
    let cfg = user()?;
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
    let (caller, whom) = (ctx.caller.clone(), ctx.whom.clone());
    let task = tokio::spawn(async move {
        let _l = space::lock(&bot.lock_path(), "the bot").await?;
        for r in bot.records() {
            h.stop_for(&bot, &r.id, delete).await?;
        }
        crate::wakes::drop_space(&bot);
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
        events::emit_for(whom, "bot.removed", Some(&bot), None, json!({"by": caller}));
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

async fn session_ls(
    host: &Arc<Host>,
    space: Option<String>,
    project: Option<String>,
    all: bool,
    whom: Option<String>,
    ctx: &Ctx,
) -> Result<Value> {
    let cfg = user()?;
    let spaces = match &space {
        Some(sp) => vec![space::parse_space(&cfg, sp, project.as_deref(), &ctx.cwd)?],
        None => space::all_spaces(&cfg),
    };
    let ids = host::session_ids(&cfg);
    let mut out = Vec::new();
    // Sessions dk serve holds that the disk does not show, under their space's label: with a listed space, or on
    // their own when no space was named (docs/specs/project-sessions.md).
    let found: std::collections::HashSet<String> =
        space::all_session_ids(&cfg).into_iter().collect();
    let mut listed: Vec<(Space, Vec<space::SessionRecord>)> = spaces
        .into_iter()
        .map(|sp| {
            let rs = sp.records();
            (sp, rs)
        })
        .collect();
    for (sp, r) in host.held_missing(&found).await {
        if let Some((_, rs)) = listed.iter_mut().find(|(s, _)| s.dir == sp.dir) {
            if !rs.iter().any(|x| x.id == r.id) {
                rs.push(r);
            }
        } else if space.is_none() {
            listed.push((sp, vec![r]));
        }
    }
    for (sp, records) in listed {
        let list: Vec<Value> = records
            .iter()
            .filter(|r| all || r.state != "ended")
            .filter(|r| whom.is_none() || r.whom == whom)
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

/// `session_show`: a session, its space, and the space's other sessions that are not `ended`.
async fn session_show(host: &Arc<Host>, id: &str, ctx: &Ctx) -> Result<Value> {
    let cfg = user()?;
    let (sp, r) = host.find_session(&cfg, id).await?;
    let ids = host::session_ids(&cfg);
    let summary = |r: &space::SessionRecord| {
        let mut v = host::session_summary(
            &sp,
            r,
            &host.activity(&r.id),
            &crate::names::handle(&r.id, &ids),
        );
        with_model(host, &sp, r, &mut v);
        v
    };
    let mut session = summary(&r);
    session["current"] = json!(ctx.session.as_deref() == Some(r.id.as_str()));
    session["forked_from"] = json!(r.forked_from);
    let sess = host.sess(&sp, &r.id)?;
    session["queued"] = json!(sess.waiting());
    session["followed_by"] = json!(sess.followed_by().await);
    let mut records = sp.records();
    let found: std::collections::HashSet<String> = ids.iter().cloned().collect();
    for (held, h) in host.held_missing(&found).await {
        if held.dir == sp.dir && !records.iter().any(|x| x.id == h.id) {
            records.push(h);
        }
    }
    let others: Vec<Value> = records
        .iter()
        .filter(|o| o.id != r.id && o.state != "ended")
        .map(summary)
        .collect();
    let port_offset = match sp.kind {
        Kind::Workspace => sp.workspace_toml().ok().map(|w| w.port_offset),
        _ => None,
    };
    Ok(json!({
        "session": session,
        "space": {
            "kind": sp.kind.as_str(),
            "name": sp.name,
            "dir": sp.dir,
            "project": sp.project,
            "port_offset": port_offset,
        },
        "others": others,
    }))
}

/// A session's model (as its agent reports it) and launcher command, from the test drive (docs/feedback.md).
fn with_model(host: &Arc<Host>, sp: &Space, r: &space::SessionRecord, v: &mut Value) {
    v["model"] = host.model(sp, &r.id);
    v["launcher"] = json!(r.launcher.acp);
}

/// `harness_ls`: the harnesses a new session in a space can use, where each launcher comes from, and the default;
/// without a space, those of the user configuration and docket itself.
fn harness_ls(sp: Option<&Space>) -> Result<Value> {
    let cfg = user()?;
    let default = match sp {
        Some(sp) => host::resolve_harness(sp, None)?,
        None => cfg
            .harness
            .clone()
            .unwrap_or_else(|| config::DEFAULT_HARNESS.into()),
    };
    let (own, own_kind, own_file) = match sp.map(|sp| (sp, sp.kind)) {
        None => (Default::default(), "user", PathBuf::new()),
        Some((sp, Kind::Bot)) => (
            config::load_bot(&sp.dir)?.launchers,
            "bot",
            sp.dir.join("bot.toml"),
        ),
        Some((sp, Kind::Workspace)) => match &sp.project {
            Some(p) => (
                config::load_project(p)?.launchers,
                "project",
                p.join("docket.toml"),
            ),
            None => (Default::default(), "project", PathBuf::new()),
        },
        // An unreadable docket.toml gives no launchers: the user's and the built-in ones are listed
        // (docs/specs/project-sessions.md).
        Some((sp, Kind::Project)) => (
            config::load_project(&sp.dir)
                .map(|pc| pc.launchers)
                .unwrap_or_default(),
            "project",
            sp.dir.join("docket.toml"),
        ),
    };
    let mut names: Vec<String> = own.keys().cloned().collect();
    names.extend(cfg.launchers.keys().cloned());
    names.extend(config::BUILTIN_HARNESSES.iter().map(|h| h.to_string()));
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
        let launcher = match sp {
            Some(sp) => host::resolve_launcher(sp, &n),
            None => host::user_launcher(&n).and_then(|l| l.ok_or_else(|| host::no_launcher(&n))),
        };
        match launcher {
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
    Ok(json!({"space": sp.map(|sp| sp.label()), "default": default, "harnesses": list}))
}

/// `project_show`: where a project is configured and what it uses; for an unreadable project, why.
async fn project_show(project: &Path) -> Result<Value> {
    let cfg = user()?;
    let toml_path = project.join("docket.toml");
    let entries: Vec<&String> = cfg
        .projects
        .iter()
        .filter(|e| inventory::matches_any(std::slice::from_ref(*e), project))
        .collect();
    let name = project
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut v = json!({
        "name": name,
        "path": project,
        "config": toml_path,
        "config_text": std::fs::read_to_string(&toml_path).unwrap_or_default(),
        "user_config": paths::user_config(),
        "inventory": entries,
        "workspaces": space::project_workspaces(project).len(),
        "workspace_folders": space::workspace_folders(project),
    });
    let pc = match config::load_project(project) {
        Ok(pc) => pc,
        Err(e) => {
            v["unreadable"] = json!(format!("{e:#}"));
            v["repos"] = json!([]);
            return Ok(v);
        }
    };
    let mut repos = Vec::new();
    for (n, rc) in &pc.repos {
        let path = pc.repo_path(project, n);
        let cloned = pc.is_cloned(project, n);
        let remote = if cloned {
            crate::project::origin_url(&path).await
        } else {
            None
        }
        .or_else(|| rc.url.clone());
        let forge = rc.forge.clone().or_else(|| pc.forge.clone()).or_else(|| {
            remote
                .as_deref()
                .and_then(crate::forge::detect)
                .map(|f| format!("{f} (from the remote)"))
        });
        repos.push(
            json!({"name": n, "path": path, "remote": remote, "url": rc.url,
            "base": rc.base, "forge": forge, "checkout": pc.checkout(n), "cloned": cloned,
            "include": rc.include}),
        );
    }
    v["repos"] = json!(repos);
    v["workspaces_dir"] = json!(pc.workspaces_dir(project));
    v["setup"] = json!(pc.setup);
    v["forge"] = json!(pc.forge);
    v["harnesses"] = harness_ls(Some(&space::project_space(project)))?;
    Ok(v)
}

/// The replay of a session log, as `update` lines; those of a message's prompt carry its ID, sender and reply address.
fn replay(path: &Path) -> Vec<Value> {
    let line = |u: Value| json!({"type": "update", "update": u});
    let mut out = Vec::new();
    for e in host::read_log(path) {
        let m = &e["message"];
        match (e["dir"].as_str(), m["method"].as_str()) {
            (Some("out"), Some("session/prompt")) => {
                let blocks = m["params"]["prompt"].as_array().cloned();
                for (n, b) in blocks.unwrap_or_default().into_iter().enumerate() {
                    let mut l = line(json!({"sessionUpdate": "user_message_chunk", "content": b}));
                    for k in ["message_id", "from", "for", "reply_to"] {
                        if let Some(v) = e.get(k) {
                            l[k] = v.clone();
                        }
                    }
                    // The line that says who wrote it is in the first one.
                    l["header"] = json!(n == 0 && e["header"] == true);
                    out.push(l);
                }
            }
            (Some("in"), Some("session/update")) => out.push(line(m["params"]["update"].clone())),
            _ => {}
        }
    }
    out
}

/// `watch`: a snapshot, then every event, and a new snapshot after changes (at most one per 100 ms).
async fn watch(
    host: Arc<Host>,
    ctx: &Ctx,
    machines: bool,
    mut lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    mut w: tokio::net::unix::OwnedWriteHalf,
) -> Result<()> {
    use tokio::sync::broadcast::error::RecvError;
    let gap = Duration::from_millis(100);
    let mut rx = events::bus().subscribe();
    write_line(
        &mut w,
        &json!({"type": "snapshot", "snapshot": snapshot(&host, ctx).await}),
    )
    .await?;
    // The linked machines' lines, each naming its machine (docs/specs/machines.md).
    let mut others = None;
    if machines {
        let (first, rx) = crate::machines::subscribe();
        for l in first {
            write_line(&mut w, &l).await?;
        }
        others = Some(rx);
    }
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
                let v = json!({"type": "snapshot", "snapshot": snapshot(&host, ctx).await});
                if write_line(&mut w, &v).await.is_err() {
                    break;
                }
            }
            m = async { others.as_mut().expect("checked").recv().await }, if others.is_some() => {
                let lines = match m {
                    Ok(l) => vec![l],
                    // Fell behind: start again from what is known now.
                    Err(RecvError::Lagged(_)) => {
                        let (first, rx) = crate::machines::subscribe();
                        others = Some(rx);
                        first
                    }
                    Err(RecvError::Closed) => break,
                };
                for l in lines {
                    if write_line(&mut w, &l).await.is_err() {
                        return Ok(());
                    }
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
/// Sessions `dk serve` holds whose space's folder is `sp`'s but whose record the disk does not show are added.
async fn space_sessions(host: &Arc<Host>, sp: &space::Space, ids: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut records = sp.records();
    let found: std::collections::HashSet<String> = records.iter().map(|r| r.id.clone()).collect();
    for (held, r) in host.held_missing(&found).await {
        if held.dir == sp.dir && held.kind == sp.kind {
            records.push(r);
        }
    }
    for r in records.iter().filter(|r| r.state != "ended") {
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
        .map(|t| json!({"id": t.id, "created": t.created, "by": t.by, "for": t.whom}))
        .collect()
}

/// Spike (docs/spikes/terminal.md): a client attached to a terminal. It gets `attached`, the recent output and
/// live output as `output` (base64), `reset` when it fell behind (the recent output follows), and `exit`; it sends `input` (text) and `resize`.
async fn term_attach(
    id: &str,
    mut lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    mut w: tokio::net::unix::OwnedWriteHalf,
) -> Result<()> {
    use base64::Engine;
    use tokio::sync::broadcast::error::RecvError;
    let b64 = |d: &[u8]| base64::engine::general_purpose::STANDARD.encode(d);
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
                Ok(Some(l)) => match serde_json::from_str::<TermMsg>(&l) {
                    Ok(TermMsg::Input { data }) => {
                        let t = t.clone();
                        let _ = tokio::task::spawn_blocking(move || t.write(data.as_bytes())).await;
                    }
                    Ok(TermMsg::Resize { cols, rows }) => {
                        if cols > 0 && rows > 0 {
                            t.resize(cols, rows);
                        }
                    }
                    Err(e) => paths::log(&format!("terminal {id}: ignored a message: {e}")),
                },
                _ => break,
            },
        }
    }
    Ok(())
}

/// What `watch` sends: every bot and every project with its workspaces, each with its sessions.
async fn snapshot(host: &Arc<Host>, ctx: &Ctx) -> Value {
    let cfg = match user() {
        Ok(c) => c,
        Err(e) => {
            return json!({"bots": [], "found_bots": [], "groups": [], "projects": [], "new_in": {"bots": null, "projects": null},
                "error": format!("{e:#}")})
        }
    };
    let ids = host::session_ids(&cfg);
    let mut bots = Vec::new();
    let listed = inventory::bots(&cfg);
    // Bots in `bots_dir` that are not in the inventory, for the page to offer (docs/specs/onboarding.md).
    let found_bots: Vec<Value> = inventory::found_bots(&cfg, &listed)
        .into_iter()
        .map(|(name, path)| json!({"name": name, "path": path}))
        .collect();
    for b in listed {
        // A bot that is not available has the default icon of its folder's name (docs/specs/icons.md).
        let icon = match &b.status {
            BotStatus::Ok(c) => icon::resolve(&b.path, icon::Owner::Bot, &c.name, c.icon.as_ref()),
            _ => icon::resolve(&b.path, icon::Owner::Bot, &folder_name(&b.path), None),
        };
        let mut bot = match b.status {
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
                let name = config::load_bot(&b.path)
                    .map(|c| c.name)
                    .unwrap_or_default();
                json!({"name": name, "path": b.path, "status": "conflict", "reason": paths, "sessions": []})
            }
        };
        bot["icon"] = icon;
        bots.push(bot);
    }
    let mut projects = Vec::new();
    for p in inventory::projects(&cfg) {
        let name = folder_name(&p.path);
        let mut list = Vec::new();
        // The project's own sessions; an unavailable project has none (docs/specs/project-sessions.md).
        let mut own = Vec::new();
        let mut terminals = Vec::new();
        if p.available {
            let sp = space::project_space(&p.path);
            own = space_sessions(host, &sp, &ids).await;
            terminals = terminals_of(&sp);
            for s in space::project_workspaces(&p.path) {
                let sessions = space_sessions(host, &s, &ids).await;
                list.push(match s.workspace_toml() {
                    Ok(w) => json!({"slug": w.slug, "title": w.title, "state": w.state,
                        "created_by": w.created_by, "for": w.whom, "repos": workspaces::repos_json(&w),
                        "sessions": sessions,
                        "prs": crate::prs::snapshot(&s),
                        // Spike: docs/spikes/terminal.md.
                        "terminals": terminals_of(&s)}),
                    Err(_) => json!({"slug": s.name, "state": "unreadable", "sessions": sessions}),
                });
            }
        }
        let icon = config::load_project(&p.path).ok().and_then(|pc| pc.icon);
        let icon = icon::resolve(&p.path, icon::Owner::Project, &name, icon.as_ref());
        projects.push(
            json!({"path": p.path, "name": name, "available": p.available, "icon": icon, "sessions": own,
                "terminals": terminals, "workspaces": list}),
        );
    }
    // Where new ones go, `null` for a setting that cannot be used (docs/specs/onboarding.md).
    let new_in = json!({"bots": cfg.new_in(config::NewIn::Bots).ok(),
        "projects": cfg.new_in(config::NewIn::Projects).ok()});
    // Who the page is on this machine, and everybody's names (docs/specs/identities.md).
    let you = ctx.person.clone().unwrap_or_else(crate::people::owner);
    json!({"bots": bots, "found_bots": found_bots, "groups": crate::groups::snapshot(host, &cfg), "projects": projects, "new_in": new_in,
        "you": you, "people": crate::people::list(&cfg), "mistakes": cfg.mistakes()})
}

/// What an attached client gets for a push; nothing for a prompt it sent itself.
fn push_line(push: Push, me: u64) -> Option<Value> {
    Some(match push {
        Push::Update(u) => json!({"type": "update", "update": u}),
        Push::UserPrompt {
            origin,
            blocks,
            meta,
        } => {
            if origin == Some(me) {
                return None;
            }
            let mut v = json!({"type": "user", "blocks": blocks});
            for (k, x) in meta.as_object().into_iter().flatten() {
                v[k] = x.clone();
            }
            v
        }
        Push::Request {
            rid,
            method,
            params,
        } => json!({"type": "request", "rid": rid, "method": method, "params": params}),
        Push::Resolved { rid, by, answer } => {
            json!({"type": "resolved", "rid": rid, "by": by, "answer": answer})
        }
        Push::State(st) => json!({"type": "state", "state": st}),
    })
}

/// A `dk acp` client attached to one session: replay, then live pushes; prompts, answers and cancel back.
async fn attach(
    host: Arc<Host>,
    ctx: &Ctx,
    id: &str,
    replay_log: bool,
    check_space: Option<(Option<String>, Option<String>)>,
    mut lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    mut w: tokio::net::unix::OwnedWriteHalf,
) -> Result<()> {
    let cfg = user()?;
    let (sp, r) = match host.find_session(&cfg, id).await {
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
    if let Some((target, project)) = check_space {
        match acp_space(&host, target.as_deref(), project.as_deref(), ctx).await {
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
    if replay_log {
        for l in replay(&sp.log_path(&r.id)) {
            write_line(&mut w, &l).await?;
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
                let push = match push {
                    Ok(p) => p,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                if let Some(v) = push_line(push, me) {
                    if write_line(&mut w, &v).await.is_err() { break; }
                }
            }
            out = out_rx.recv() => {
                if let Some(v) = out {
                    // The end of a turn. The turn's output is in `rx` by now, and must reach the client first.
                    for _ in 0..rx.len() {
                        match rx.try_recv() {
                            Ok(p) => {
                                if let Some(v) = push_line(p, me) {
                                    if write_line(&mut w, &v).await.is_err() { return Ok(()); }
                                }
                            }
                            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        }
                    }
                    if write_line(&mut w, &v).await.is_err() { break; }
                }
            }
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                let m = match serde_json::from_str::<AttachMsg>(&line) {
                    Ok(m) => m,
                    Err(e) => {
                        paths::log(&format!("session {}: ignored a message: {e}", r.id));
                        continue;
                    }
                };
                match m {
                    AttachMsg::Prompt { pid, blocks } => {
                        let (dtx, drx) = tokio::sync::oneshot::channel();
                        let tx = tx.clone();
                        let who = Asker::new(ctx.caller.clone(), whom(&host, ctx).await);
                        match host.send(&sess, blocks, Some(me), who, Some(dtx)).await {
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
                    AttachMsg::Answer { rid, result, by } => {
                        let by = by.unwrap_or_else(|| "an ACP client".into());
                        let _ = host.answer(&sess, &by, rid, Answer::Raw(result)).await;
                    }
                    AttachMsg::Cancel => host.cancel(&sess, Some(me)).await,
                }
            }
        }
    }
    Ok(())
}
