//! What docket's Mac app does apart from its window (docs/specs/app.md): finding or starting `dk serve`, reading
//! the login shell's environment for it, the sessions a stop would interrupt, and which navigations the window
//! follows. `main.rs` puts it in a window; the tests run it through the binary's `__startup` and `__busy`.

pub mod notify;

use anyhow::Result;
use docket::daemon::{self, Answer};
use docket::protocol::Request;
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

/// The port of an installed app's page: not dk-web's 7766, since the page keeps its open tabs per address.
pub const PORT: u16 = 7767;
/// How long the login shell may take to give its environment: five seconds, scaled by `DOCKET_TIMEOUT_SCALE`.
pub fn env_limit() -> Duration {
    docket::paths::timeout(5)
}
/// How many lines of `serve.log` the window shows when `dk serve` does not start.
pub const LOG_LINES: usize = 20;

/// The `dk` this app was built with: beside it, in the bundle or in Cargo's target folder.
pub fn dk() -> PathBuf {
    let exe = docket::instance::this_binary().unwrap_or_default();
    exe.with_file_name("dk")
}

/// The environment of a login shell, which an app opened from Finder lacks, and a note for the window when it could
/// not be read and `dk serve` gets the app's own.
pub fn login_env(limit: Duration) -> (Vec<(String, String)>, Option<String>) {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/zsh".into());
    const MARK: &str = "\0__docket_env__\0";
    const END: &str = "\0__docket_env_end__\0";
    let mut cmd = Command::new(&shell);
    cmd.args([
        "-l",
        "-i",
        "-c",
        "printf '\\000__docket_env__\\000'; /usr/bin/env -0; printf '\\000__docket_env_end__\\000'",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    // A group of its own, so that what the shell starts ends with it on a timeout.
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
    let own = |why: String| {
        (
            Vec::new(),
            Some(format!(
                "{why}, so dk serve has the app's own environment: harnesses on your shell's PATH may be missing."
            )),
        )
    };
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return own(format!("Your login shell {shell} did not run ({e})")),
    };
    let mut out = child.stdout.take().expect("piped");
    // Up to the end mark, not the end of the output: a process the shell's startup files leave running can hold that
    // open for as long as it runs.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut all, mut part) = (Vec::new(), [0u8; 8192]);
        let mut sent = false;
        // After the end mark it reads on, so that such a process can still write.
        while let Ok(n @ 1..) = out.read(&mut part) {
            if sent {
                continue;
            }
            all.extend_from_slice(&part[..n]);
            let text = String::from_utf8_lossy(&all);
            let env = text.split_once(MARK).and_then(|(_, t)| t.split_once(END));
            if let Some((env, _)) = env {
                let _ = tx.send(env.to_string());
                sent = true;
            }
        }
    });
    let env = match rx.recv_timeout(limit) {
        Ok(env) => env,
        Err(RecvTimeoutError::Timeout) => {
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
            return own(format!(
                "Your login shell {shell} gave no environment within {} s",
                limit.as_secs_f64()
            ));
        }
        Err(RecvTimeoutError::Disconnected) => {
            std::thread::spawn(move || child.wait());
            return own(format!("Your login shell {shell} gave no environment"));
        }
    };
    // Reap the shell when it ends.
    std::thread::spawn(move || child.wait());
    let vars = env
        .split('\0')
        .filter_map(|kv| kv.split_once('='))
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    (vars, None)
}

/// What the app found when it opened, or after "Start" or "Try again".
#[derive(Debug, Clone, PartialEq)]
pub enum Startup {
    /// A `dk serve` of this build answers; `started` when the app started it, with a note for the window.
    Ready { started: bool, note: Option<String> },
    /// A `dk serve` of another build answers: its build, or none for one older than build ids.
    OtherBuild(Option<String>),
    /// None answered and none started: the error and the end of `serve.log`.
    Failed { error: String, log: String },
}

impl Startup {
    pub fn to_json(&self) -> Value {
        match self {
            Startup::Ready { started, note } => {
                json!({"state": "ready", "started": started, "note": note})
            }
            Startup::OtherBuild(b) => json!({"state": "other_build", "build": b}),
            Startup::Failed { error, log } => {
                json!({"state": "failed", "error": error, "log": log})
            }
        }
    }
}

/// Connect to the `dk serve` that answers on the socket, or start one with the login shell's environment, detached.
pub fn connect_or_start() -> Startup {
    match daemon::ping(Duration::from_secs(2)) {
        Answer::Same => Startup::Ready {
            started: false,
            note: None,
        },
        Answer::Other(b) => Startup::OtherBuild(b),
        Answer::None => start(),
    }
}

/// Start `dk serve` with the `dk` of this build.
pub fn start() -> Startup {
    let (env, note) = login_env(env_limit());
    let config = docket::instance::current().config.clone();
    match daemon::start(&dk(), &config, &env) {
        Ok(()) => Startup::Ready {
            started: true,
            note,
        },
        Err(e) => Startup::Failed {
            error: format!("{e:#}"),
            log: daemon::log_tail(LOG_LINES),
        },
    }
}

/// Stop the running `dk serve`.
pub fn stop() -> Result<()> {
    docket::client::request(Request::Stop)?;
    daemon::wait_gone()
}

/// Stop the running `dk serve` of another build and start this build's. Fails when the running one does not stop;
/// then none is started.
pub fn restart() -> Result<Startup> {
    stop()?;
    Ok(start())
}

/// A line for the window when handlers of mine show notifications with another `dk` than the running one's: an older
/// build does not know the app, and a development build looks for its own, so clicking what they show leads nowhere.
pub fn handlers_note() -> Option<String> {
    let user = docket::config::load_user().ok()?;
    let mut others: Vec<PathBuf> = Vec::new();
    for h in &user.on {
        if let Some(p) = notify_program(&h.run) {
            if !others.contains(&p) && !is_current(&p) {
                others.push(p);
            }
        }
    }
    if others.is_empty() {
        return None;
    }
    let names: Vec<String> = others.iter().map(|p| p.display().to_string()).collect();
    Some(format!(
        "Notification handlers in {} run another dk ({}), so clicking their notifications does not open docket. \
         Write `dk __notify` there instead.",
        docket::paths::user_config().display(),
        names.join(", ")
    ))
}

/// The `dk` a handler runs as `<path>/dk __notify`; none for one found on `PATH`, which is the daemon's, and for a
/// command that is not of this form.
fn notify_program(run: &str) -> Option<PathBuf> {
    let run = run.trim();
    let (program, rest) = match run.chars().next()? {
        q @ ('\'' | '"') => run[1..].split_once(q)?,
        _ => run.split_once(char::is_whitespace)?,
    };
    if rest.split_whitespace().next() != Some("__notify") || !program.contains('/') {
        return None;
    }
    Some(docket::paths::expand_tilde(program))
}

fn is_current(dk: &std::path::Path) -> bool {
    // A development app and its dk are of one instance; for an installed one, a development dk is of another.
    if docket::instance::current().dev.is_none() && docket::instance::is_development(dk) {
        return false;
    }
    Command::new(dk)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == format!("dk {}", docket::BUILD))
}

/// The sessions that are working or waiting, as `<space> › <title> (working)`: what stopping `dk serve` interrupts.
pub fn busy() -> Result<Vec<String>> {
    let list = docket::client::request(Request::SessionLs {
        space: None,
        project: None,
        all: false,
        r#for: None,
        mine: false,
    })?;
    let mut out = Vec::new();
    for group in list.as_array().into_iter().flatten() {
        for s in group["sessions"].as_array().into_iter().flatten() {
            let activity = s["activity"].as_str().unwrap_or("");
            if activity == "working" || activity == "waiting" {
                let name = s["title"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .or(s["handle"].as_str())
                    .unwrap_or("");
                out.push(format!(
                    "{} › {name} ({activity})",
                    group["space"].as_str().unwrap_or("")
                ));
            }
        }
    }
    Ok(out)
}

/// The sessions in a dialog's text, or that they are not known.
pub fn busy_text(busy: &Result<Vec<String>>) -> String {
    let busy = match busy {
        Ok(b) => b,
        Err(e) => {
            return format!(
                "docket could not find out which sessions are working or waiting; any that are would be interrupted.\n\n{e:#}"
            )
        }
    };
    if busy.is_empty() {
        return "No session is working or waiting.".into();
    }
    let mut t = String::from("These sessions are working or waiting, and would be interrupted:");
    for b in busy {
        t.push_str("\n• ");
        t.push_str(b);
    }
    t
}

/// What the page can ask of the app (docs/specs/app.md, "The window and the page").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Start `dk serve`: the banner's "Start".
    Start,
    /// Start `dk serve` again after it did not start: "Try again".
    Retry,
    /// Open the system's settings of docket's notifications: the button in "Needs you" while they are off.
    Notifications,
    /// What the window shows once a page of docket's origin loaded, from the app's own check: docket's page
    /// (`true`), or anything else, such as dk-web's page for a request without the token (`false`).
    Shown(bool),
}

/// What the window does with a navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    /// docket's page or the app's own: follow it.
    Follow,
    /// Anywhere else: open it in the browser instead.
    Browser,
    /// A link the app catches, with this launch's key.
    App(Action),
    /// Nothing: a caught link without the key, or a scheme nothing opens.
    Nothing,
}

/// Decide a navigation of the window to `url`. `page` is the origin of docket's page, `key` this launch's.
pub fn navigation(url: &str, page: &str, key: &str) -> Nav {
    let Ok(u) = url::Url::parse(url) else {
        return Nav::Nothing;
    };
    match u.scheme() {
        "docket-app" => {
            let given = u.query_pairs().find(|(k, _)| k == "k").map(|(_, v)| v);
            if !given.is_some_and(|g| same(&g, key)) {
                return Nav::Nothing;
            }
            match u.host_str() {
                Some("start") => Nav::App(Action::Start),
                Some("retry") => Nav::App(Action::Retry),
                Some("notifications") => Nav::App(Action::Notifications),
                Some("shown") => Nav::App(Action::Shown(
                    u.query_pairs().any(|(k, v)| k == "docket" && v == "1"),
                )),
                _ => Nav::Nothing,
            }
        }
        // The app's own page (Tauri's scheme), and the blank page of a new webview.
        "tauri" if u.host_str() == Some("localhost") => Nav::Follow,
        "about" if url == "about:blank" => Nav::Follow,
        "http" | "https" if u.origin().ascii_serialization() == page => Nav::Follow,
        "http" | "https" | "mailto" => Nav::Browser,
        _ => Nav::Nothing,
    }
}

/// What a shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// A command of docket's page, as called there: `window.docketApp.commands.<this>`.
    Page(&'static str),
    /// The page's `closeTab()`; without a tab, or without docket's page, the window closes.
    CloseTab,
    CloseWindow,
}

/// A shortcut: an item of the menu (docs/specs/app.md, "Keyboard").
#[derive(Debug, Clone, Copy)]
pub struct Shortcut {
    /// The item's identifier.
    pub id: &'static str,
    pub label: &'static str,
    /// As Tauri reads it: `Cmd+`, perhaps `Shift+`, and the key.
    pub keys: &'static str,
    pub does: Does,
    /// A line of the menu comes before it.
    pub apart: bool,
}

const fn item(
    id: &'static str,
    label: &'static str,
    keys: &'static str,
    does: Does,
    apart: bool,
) -> Shortcut {
    Shortcut {
        id,
        label,
        keys,
        does,
        apart,
    }
}

/// The menu "File".
pub const FILE: &[Shortcut] = &[
    item(
        "new_session",
        "New Session…",
        "Cmd+T",
        Does::Page("newSession()"),
        false,
    ),
    item(
        "new_terminal",
        "New Terminal",
        "Cmd+Shift+T",
        Does::Page("newTerminal()"),
        false,
    ),
    item("close_tab", "Close Tab", "Cmd+W", Does::CloseTab, true),
    item(
        "close_window",
        "Close Window",
        "Cmd+Shift+W",
        Does::CloseWindow,
        false,
    ),
];

/// The menu "Go".
pub const GO: &[Shortcut] = &[
    item("go_to", "Go to…", "Cmd+K", Does::Page("goTo()"), false),
    item(
        "next",
        "Next That Needs You",
        "Cmd+J",
        Does::Page("next()"),
        false,
    ),
    item("needs", "Needs You", "Cmd+0", Does::Page("needs()"), false),
    item(
        "left",
        "Tab to the Left",
        "Cmd+Shift+[",
        Does::Page("left()"),
        true,
    ),
    item(
        "right",
        "Tab to the Right",
        "Cmd+Shift+]",
        Does::Page("right()"),
        false,
    ),
    item("tab_1", "Tab 1", "Cmd+1", Does::Page("tab(1)"), true),
    item("tab_2", "Tab 2", "Cmd+2", Does::Page("tab(2)"), false),
    item("tab_3", "Tab 3", "Cmd+3", Does::Page("tab(3)"), false),
    item("tab_4", "Tab 4", "Cmd+4", Does::Page("tab(4)"), false),
    item("tab_5", "Tab 5", "Cmd+5", Does::Page("tab(5)"), false),
    item("tab_6", "Tab 6", "Cmd+6", Does::Page("tab(6)"), false),
    item("tab_7", "Tab 7", "Cmd+7", Does::Page("tab(7)"), false),
    item("tab_8", "Tab 8", "Cmd+8", Does::Page("tab(8)"), false),
    item(
        "last_tab",
        "Last Tab",
        "Cmd+9",
        Does::Page("lastTab()"),
        false,
    ),
];

/// The shortcut of a menu item.
pub fn shortcut(id: &str) -> Option<&'static Shortcut> {
    FILE.iter().chain(GO).find(|s| s.id == id)
}

/// Compare in constant time.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// A new key for this launch's links, 32 hex characters.
pub fn new_key() -> String {
    let mut b = [0u8; 16];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "http://127.0.0.1:7767";
    const KEY: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn the_window_follows_only_docket_and_its_own_page() {
        assert_eq!(
            navigation("http://127.0.0.1:7767/?token=x", PAGE, KEY),
            Nav::Follow
        );
        assert_eq!(
            navigation("http://127.0.0.1:7767/#app=1", PAGE, KEY),
            Nav::Follow
        );
        assert_eq!(
            navigation("tauri://localhost/index.html", PAGE, KEY),
            Nav::Follow
        );
        assert_eq!(navigation("about:blank", PAGE, KEY), Nav::Follow);
        // Another port, host or scheme is somewhere else.
        assert_eq!(
            navigation("http://127.0.0.1:7766/", PAGE, KEY),
            Nav::Browser
        );
        assert_eq!(
            navigation("http://localhost:7767/", PAGE, KEY),
            Nav::Browser
        );
        assert_eq!(
            navigation("https://github.com/x/y/pull/1", PAGE, KEY),
            Nav::Browser
        );
        assert_eq!(navigation("mailto:a@example.com", PAGE, KEY), Nav::Browser);
        assert_eq!(navigation("file:///etc/passwd", PAGE, KEY), Nav::Nothing);
        assert_eq!(navigation("javascript:alert(1)", PAGE, KEY), Nav::Nothing);
        assert_eq!(navigation("tauri://elsewhere/", PAGE, KEY), Nav::Nothing);
    }

    #[test]
    fn caught_links_need_this_launchs_key() {
        let link = |what: &str, k: &str| format!("docket-app://{what}?k={k}");
        assert_eq!(
            navigation(&link("start", KEY), PAGE, KEY),
            Nav::App(Action::Start)
        );
        assert_eq!(
            navigation(&link("retry", KEY), PAGE, KEY),
            Nav::App(Action::Retry)
        );
        // The same links in an agent's text, without the key or with another, do nothing.
        assert_eq!(navigation("docket-app://start", PAGE, KEY), Nav::Nothing);
        assert_eq!(navigation(&link("start", ""), PAGE, KEY), Nav::Nothing);
        assert_eq!(
            navigation("docket-app://notifications", PAGE, KEY),
            Nav::Nothing
        );
        assert_eq!(
            navigation(
                &link("start", "ffffffffffffffffffffffffffffffff"),
                PAGE,
                KEY
            ),
            Nav::Nothing
        );
        assert_eq!(
            navigation(&format!("{}&docket=1", link("shown", KEY)), PAGE, KEY),
            Nav::App(Action::Shown(true))
        );
        assert_eq!(
            navigation(&format!("{}&docket=0", link("shown", KEY)), PAGE, KEY),
            Nav::App(Action::Shown(false))
        );
        assert_eq!(
            navigation("docket-app://shown?k=&docket=1", PAGE, KEY),
            Nav::Nothing
        );
        assert_eq!(navigation(&link("stop", KEY), PAGE, KEY), Nav::Nothing);
        assert_eq!(
            navigation(&link("notifications", KEY), PAGE, KEY),
            Nav::App(Action::Notifications)
        );
    }

    #[test]
    fn the_dk_of_a_notification_handler() {
        let p = |run: &str| notify_program(run).map(|p| p.display().to_string());
        assert_eq!(p("'/a b/dk' __notify").as_deref(), Some("/a b/dk"));
        assert_eq!(p("/a/dk __notify").as_deref(), Some("/a/dk"));
        // The daemon's own, and other commands.
        assert_eq!(p("dk __notify"), None);
        assert_eq!(p("/a/dk notify x"), None);
        assert_eq!(p("say hello"), None);
        assert_eq!(p(""), None);
    }

    #[test]
    fn every_shortcut_uses_cmd_and_calls_a_command_the_page_has() {
        let page = include_str!("../../docket-web/web/app.js");
        let mut seen = std::collections::HashSet::new();
        for s in FILE.iter().chain(GO) {
            assert!(s.keys.starts_with("Cmd+"), "{s:?}");
            assert!(seen.insert(s.keys) && seen.insert(s.id), "{s:?} is double");
            assert_eq!(shortcut(s.id).map(|x| x.keys), Some(s.keys));
            let call = match s.does {
                Does::Page(c) => c,
                Does::CloseTab => "closeTab()",
                Does::CloseWindow => continue,
            };
            let name = call.split_once('(').unwrap().0;
            assert!(page.contains(&format!("{name}: command(")), "{name}");
        }
    }

    #[test]
    fn keys_differ_per_launch() {
        let (a, b) = (new_key(), new_key());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }

    #[test]
    fn the_dialog_names_busy_sessions() {
        assert_eq!(busy_text(&Ok(vec![])), "No session is working or waiting.");
        let t = busy_text(&Ok(vec!["proj › w › fix (working)".into()]));
        assert!(
            t.contains("would be interrupted") && t.contains("• proj › w › fix (working)"),
            "{t}"
        );
        // Not knowing is not the same as none.
        let t = busy_text(&Err(anyhow::anyhow!("dk serve closed the connection")));
        assert!(
            t.contains("could not find out") && t.contains("dk serve closed the connection"),
            "{t}"
        );
        assert!(!t.contains("No session"), "{t}");
    }
}
