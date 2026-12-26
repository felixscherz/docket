//! docket's Mac app (docs/specs/app.md): docket's page in a window of its own, with the bridge of `docket-web` in
//! this process and `dk serve` found or started outside it.
//!
//! `docket-app __startup` and `docket-app __busy` run the start-up and the list of busy sessions without a window,
//! printing JSON, and `docket-app __notifications` the notifications with a stub for macOS; `docket-app __handlers`
//! prints what it says about the notification handlers, and `docket-app __shortcuts` presses every shortcut and prints
//! the menu item it reached. All are for the tests.

mod login;
mod mac;

use docket_app::{Action, Does, Nav, Shortcut, Startup};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::menu::{
    CheckMenuItem, CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder, PredefinedMenuItem,
    SubmenuBuilder,
};
use tauri::webview::cookie::SameSite;
use tauri::webview::{Cookie, NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent, Wry,
};

/// What the window's handlers share.
struct Shared {
    app: AppHandle,
    /// The origin of docket's page, and its address with this launch's key.
    origin: String,
    page: String,
    /// The cookie that logs in to docket's page: its name and value.
    cookie: (String, String),
    key: String,
    /// What the app's own page shows when it loads.
    own: Mutex<serde_json::Value>,
    /// Lines for docket's page's banner, shown once it has loaded.
    notices: Mutex<Vec<String>>,
    /// docket's page opens once `about:blank` has loaded.
    opening: AtomicBool,
    /// A start is under way: "Start" and "Try again" do nothing meanwhile.
    starting: AtomicBool,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn shared() -> &'static Shared {
    SHARED.get().expect("set up")
}

fn main() {
    let arg = std::env::args().nth(1);
    if let Err(e) = docket_web::settle("docket") {
        eprintln!("docket: {e:#}");
        std::process::exit(1);
    }
    match arg.as_deref() {
        Some("__startup") => {
            println!("{}", docket_app::connect_or_start().to_json());
            return;
        }
        Some("__busy") => {
            let busy = docket_app::busy();
            let text = docket_app::busy_text(&busy);
            return println!("{}", json!({"busy": busy.ok(), "text": text}));
        }
        Some("__handlers") => return println!("{}", json!(docket_app::handlers_note())),
        Some("__shortcuts") => return shortcuts(),
        Some("__notifications") => {
            let delivered = std::env::args().nth(2).unwrap_or_default();
            return docket_app::notify::stub(&delivered);
        }
        _ => {}
    }
    // The bridge, in a runtime of its own; it serves for as long as the app runs.
    let own = docket::instance::current().dev.is_some();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        rt.block_on(async move {
            let port = match own {
                true => docket_web::Port::Exactly(0),
                false => docket_web::Port::Prefer(docket_app::PORT),
            };
            match docket_web::Bridge::bind(port).await {
                Ok(b) => {
                    let _ = tx.send(Ok((b.origin(), b.cookie())));
                    if let Err(e) = b.serve(std::future::pending()).await {
                        eprintln!("docket: the page stopped: {e:#}");
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        });
    });
    let (origin, cookie) = match rx.recv().expect("the bridge answers") {
        Ok(v) => v,
        Err(e) => {
            eprintln!("docket: {e:#}");
            std::process::exit(1);
        }
    };
    eprintln!("docket: the page is on {origin}");
    let key = docket_app::new_key();
    let page = format!("{origin}/#app={key}");

    // Before macOS hands over the click that opened the app.
    mac::take_clicks();

    tauri::Builder::default()
        .setup(move |app| {
            let _ = SHARED.set(Shared {
                app: app.handle().clone(),
                origin,
                page,
                cookie,
                key,
                own: Mutex::new(json!({"state": "starting"})),
                notices: Mutex::new(Vec::new()),
                opening: AtomicBool::new(false),
                starting: AtomicBool::new(true),
            });
            login::settle();
            let at_login = menu(app)?;
            app.on_menu_event(move |app, e| chosen(app, e.id().as_ref(), &at_login));
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("docket")
                .inner_size(1280., 820.)
                .min_inner_size(640., 400.)
                // A development instance's page is on a new port every launch, so nothing it stores would be found
                // again: it gets a store that ends with the app, which also means no cookie from earlier runs.
                .incognito(own)
                // Opened at login, it waits in the Dock.
                .visible(!login::opened_at_login())
                .on_navigation(navigate)
                .on_new_window(|u, _| {
                    if matches!(decide(&u), Nav::Browser) {
                        browser(&u);
                    }
                    NewWindowResponse::Deny
                })
                .on_page_load(|w, p| {
                    if p.event() == PageLoadEvent::Finished {
                        let u = p.url();
                        eprintln!(
                            "docket: loaded {}{}",
                            u.origin().ascii_serialization(),
                            u.path()
                        );
                        loaded(&w, u);
                    }
                })
                .build()?;
            mac::start();
            std::thread::spawn(|| {
                begin(docket_app::connect_or_start());
                if let Some(n) = docket_app::handlers_note() {
                    notice(n);
                }
            });
            Ok(())
        })
        // Closing the window hides it; the app stays in the Dock.
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("docket's window")
        .run(|app, e| {
            if let RunEvent::Reopen { .. } = e {
                show(app);
            }
        });
}

fn window() -> Option<WebviewWindow> {
    shared().app.get_webview_window("main")
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn decide(u: &Url) -> Nav {
    let s = shared();
    docket_app::navigation(u.as_str(), &s.origin, &s.key)
}

/// Whether the window follows a navigation: docket's page and the app's own only.
fn navigate(u: &Url) -> bool {
    match decide(u) {
        Nav::Follow => true,
        Nav::Browser => {
            browser(u);
            false
        }
        Nav::App(Action::Shown(ok)) => {
            shown(ok);
            false
        }
        Nav::App(Action::Notifications) => {
            mac::open_settings();
            false
        }
        Nav::App(a) => {
            std::thread::spawn(move || act(a));
            false
        }
        Nav::Nothing => false,
    }
}

fn browser(u: &Url) {
    let _ = std::process::Command::new("/usr/bin/open")
        .arg(u.as_str())
        .spawn();
}

/// A page finished loading: fill the app's own in, or give docket's the lines that wait for it.
fn loaded(w: &WebviewWindow, u: &Url) {
    let s = shared();
    if u.as_str() == "about:blank" {
        if s.opening.swap(false, Ordering::SeqCst) {
            go(&s.page);
        }
    } else if u.scheme() == "tauri" {
        let state = s.own.lock().unwrap().clone();
        let _ = w.eval(format!("show({state})"));
    } else if u.as_str().starts_with(&s.origin) {
        // Whether this is docket's page, logged in, or the bridge's page for a request without the token.
        let _ = w.eval(SHOWN.replace("KEY", &s.key));
        for n in s.notices.lock().unwrap().drain(..) {
            let _ = w.eval(format!(
                "window.docketApp && window.docketApp.notice({})",
                json!(n)
            ));
        }
    }
}

/// Tell the app whether the window shows docket's page: its script has run (`window.docketApp`), or the page has no
/// such script, as the bridge's page for a request without the cookie has not, or it has not run within 10 s.
const SHOWN: &str = "(() => {
  const t0 = Date.now();
  const tell = (ok) => { location.href = 'docket-app://shown?k=KEY&docket=' + (ok ? 1 : 0); };
  const look = () => {
    if (window.docketApp) return tell(true);
    if (!document.querySelector('script[src*=\"app.js\"]') || Date.now() - t0 > 10000) return tell(false);
    setTimeout(look, 50);
  };
  look();
})()";

/// What the window shows once a page of docket's origin loaded. When it is not docket's page, the app's own says so.
fn shown(docket: bool) {
    if docket {
        eprintln!("docket: the window shows docket's page");
        return;
    }
    eprintln!("docket: the window shows no docket page: the bridge refused the app's login");
    let s = shared();
    let retry = format!("docket-app://retry?k={}", s.key);
    *s.own.lock().unwrap() = json!({
        "state": "refused",
        "error": "docket's page did not let the app in: the bridge refused its login.",
        "retry": retry,
    });
    go("tauri://localhost/index.html");
}

/// Put a line in docket's page's banner, now when it shows, else when it loads.
fn notice(text: String) {
    let s = shared();
    s.notices.lock().unwrap().push(text);
    if let Some(w) = window() {
        if w.url().is_ok_and(|u| u.as_str().starts_with(&s.origin)) {
            for n in s.notices.lock().unwrap().drain(..) {
                let _ = w.eval(format!(
                    "window.docketApp && window.docketApp.notice({})",
                    json!(n)
                ));
            }
        }
    }
}

/// Open docket's page, logged in. WebKit sends the cookie of `/?token=` neither on the request its redirect makes
/// nor, being `SameSite=Strict`, on a navigation away from the app's own page, which it counts as coming from
/// another site; either way the window got the bridge's 401 page. So the app puts that cookie in the window's store
/// itself and opens the page from `about:blank` (see `loaded`), without the token in the window's address.
fn open_page() {
    let s = shared();
    let Some(w) = window() else { return };
    let (name, value) = s.cookie.clone();
    let cookie = Cookie::build((name, value))
        .domain("127.0.0.1")
        .path("/")
        .http_only(true)
        .same_site(SameSite::Strict)
        .build();
    if let Err(e) = w.set_cookie(cookie) {
        eprintln!("docket: cannot set the page's cookie: {e}");
    }
    s.opening.store(true, Ordering::SeqCst);
    go("about:blank");
}

fn go(url: &str) {
    if let (Some(w), Ok(u)) = (window(), url.parse()) {
        let _ = w.navigate(u);
    }
}

/// Act on what a start found. Runs off the main thread: it may wait on a dialog.
fn begin(found: Startup) {
    let s = shared();
    match found {
        Startup::Ready { note, .. } => {
            if let Some(n) = note {
                s.notices.lock().unwrap().push(n);
            }
            open_page();
        }
        Startup::OtherBuild(build) => {
            open_page();
            other_build(build);
        }
        Startup::Failed { error, log } => {
            let retry = format!("docket-app://retry?k={}", s.key);
            *s.own.lock().unwrap() =
                json!({"state": "failed", "error": error, "log": log, "retry": retry});
            match window().and_then(|w| w.url().ok()) {
                Some(u) if u.scheme() == "tauri" => {
                    let state = s.own.lock().unwrap().clone();
                    if let Some(w) = window() {
                        let _ = w.eval(format!("show({state})"));
                    }
                }
                _ => go("tauri://localhost/index.html"),
            }
        }
    }
    s.starting.store(false, Ordering::SeqCst);
}

/// The running `dk serve` is of another build: offer to restart it, naming what that would interrupt.
fn other_build(build: Option<String>) {
    let s = shared();
    let theirs = build.unwrap_or_else(|| "one from before build ids".into());
    let busy = docket_app::busy();
    let restart = ask(
        "Restart dk serve?",
        format!(
            "The running dk serve is another build ({theirs}) than this app ({}).\n\n{}",
            docket::BUILD,
            docket_app::busy_text(&busy)
        ),
        &["Restart dk serve", "Keep this one"],
    ) == Some(0);
    if restart {
        s.starting.store(true, Ordering::SeqCst);
        match docket_app::restart() {
            // The old one may stop yet: then the page's banner offers "Start".
            Err(e) => {
                ask("dk serve did not stop", format!("{e:#}"), &["OK"]);
            }
            Ok(Startup::Ready { note, .. }) => {
                if let Some(n) = note {
                    notice(n);
                }
            }
            Ok(failed) => begin(failed),
        }
        s.starting.store(false, Ordering::SeqCst);
    } else {
        notice(format!(
            "dk serve is another build ({theirs}) than this app ({}); docket goes on with it as far as it can.",
            docket::BUILD
        ));
    }
}

/// "Start" in the banner, "Try again" on the app's page.
fn act(a: Action) {
    let s = shared();
    if s.starting.swap(true, Ordering::SeqCst) {
        return;
    }
    let found = match docket::daemon::ping(std::time::Duration::from_secs(2)) {
        docket::daemon::Answer::None => docket_app::start(),
        _ => Startup::Ready {
            started: false,
            note: None,
        },
    };
    match (a, found) {
        // The page reconnects by itself.
        (Action::Start, Startup::Ready { note, .. }) => {
            if let Some(n) = note {
                notice(n);
            }
            s.starting.store(false, Ordering::SeqCst);
        }
        (_, found) => begin(found),
    }
}

/// The menu; every shortcut is an item of it. The item "Open at Login" is returned, for its check mark.
fn menu(app: &tauri::App) -> tauri::Result<CheckMenuItem<Wry>> {
    let quit_stop = MenuItemBuilder::with_id("quit_stop", "Quit and Stop dk serve").build(app)?;
    let at_login = CheckMenuItemBuilder::with_id("open_at_login", "Open at Login")
        .enabled(login::available())
        .checked(login::on())
        .build(app)?;
    let docket = SubmenuBuilder::new(app, "docket")
        .item(&PredefinedMenuItem::about(app, Some("About docket"), None)?)
        .separator()
        .item(&at_login)
        .separator()
        .item(&PredefinedMenuItem::hide(app, None)?)
        .item(&PredefinedMenuItem::hide_others(app, None)?)
        .item(&PredefinedMenuItem::show_all(app, None)?)
        .separator()
        .item(&quit_stop)
        .item(&PredefinedMenuItem::quit(app, Some("Quit docket"))?)
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;
    let win = SubmenuBuilder::new(app, "Window")
        .item(&PredefinedMenuItem::minimize(app, None)?)
        .build()?;
    let of = |title: &str, items: &[Shortcut]| {
        let mut m = SubmenuBuilder::new(app, title);
        for s in items {
            if s.apart {
                m = m.separator();
            }
            m = m.item(
                &MenuItemBuilder::with_id(s.id, s.label)
                    .accelerator(s.keys)
                    .build(app)?,
            );
        }
        m.build()
    };
    let (file, go_menu) = (of("File", docket_app::FILE)?, of("Go", docket_app::GO)?);
    app.set_menu(
        MenuBuilder::new(app)
            .items(&[&docket, &file, &edit, &go_menu, &win])
            .build()?,
    )?;
    Ok(at_login)
}

/// An item of the menu was chosen, with the mouse or its shortcut.
fn chosen(app: &AppHandle, id: &str, at_login: &CheckMenuItem<Wry>) {
    match id {
        "quit_stop" => {
            std::thread::spawn(quit_and_stop);
        }
        "open_at_login" => {
            login::turn(!login::on());
            let _ = at_login.set_checked(login::on());
        }
        _ => {
            if let Some(s) = docket_app::shortcut(id) {
                run_shortcut(app, s);
            }
        }
    }
}

fn run_shortcut(app: &AppHandle, s: &Shortcut) {
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    let docket = w
        .url()
        .is_ok_and(|u| u.as_str().starts_with(&shared().origin));
    let call = |c: &str| format!("window.docketApp?.commands?.{c}");
    match s.does {
        Does::Page(c) => {
            // Also when the window was closed: the command is to be seen.
            if !w.is_focused().unwrap_or(false) {
                show(app);
            }
            if docket {
                let _ = w.eval(call(c));
            }
        }
        // A tab of a window I do not see stays.
        Does::CloseTab if docket => {
            if w.is_visible().unwrap_or(false) {
                let window = w.clone();
                let _ = w.eval_with_callback(call("closeTab()"), move |closed| {
                    if closed == "false" {
                        let _ = window.hide();
                    }
                });
            }
        }
        Does::CloseTab | Does::CloseWindow => {
            let _ = w.hide();
        }
    }
}

/// `docket-app __shortcuts`: the menu without a window. It presses each shortcut and prints, one JSON object per line,
/// `{"pressed": id}` and the `{"chosen": id}` that came of it.
fn shortcuts() {
    let app = tauri::Builder::default()
        .setup(|app| {
            menu(app)?;
            app.on_menu_event(|_, e| println!("{}", json!({"chosen": e.id().as_ref()})));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("docket's menu");
    app.run(|app, e| {
        if let RunEvent::Ready = e {
            for s in docket_app::FILE.iter().chain(docket_app::GO) {
                let (typed, taken) = mac::press(s.keys);
                println!(
                    "{}",
                    json!({"pressed": s.id, "typed": typed, "taken": taken})
                );
            }
            // The items report through the event loop.
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(2));
                app.exit(0);
            });
        }
    });
}

/// "Quit and Stop dk serve": name what it interrupts, ask, stop, quit. A failed stop leaves the app open.
fn quit_and_stop() {
    let app = &shared().app;
    if docket::client::connect().is_err() {
        return app.exit(0);
    }
    let busy = docket_app::busy();
    let stop = ask(
        "Stop dk serve and quit docket?",
        docket_app::busy_text(&busy),
        &["Stop and Quit", "Cancel"],
    );
    if stop != Some(0) {
        return;
    }
    match docket_app::stop() {
        Ok(()) => app.exit(0),
        Err(e) => {
            ask("dk serve did not stop", format!("{e:#}"), &["OK"]);
        }
    }
}

/// An alert of the app's own, modal, on the main thread; this one waits for it. The index of the button chosen,
/// the first being the default; none when the alert could not be shown.
fn ask(title: &str, text: String, buttons: &[&str]) -> Option<usize> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication};
    use objc2_foundation::NSString;
    let (tx, rx) = std::sync::mpsc::channel();
    let (title, buttons): (String, Vec<String>) = (
        title.into(),
        buttons.iter().map(|b| b.to_string()).collect(),
    );
    let app = shared().app.clone();
    let shown = app.run_on_main_thread(move || {
        let mtm = MainThreadMarker::new().expect("the main thread");
        show(&shared().app);
        NSApplication::sharedApplication(mtm).activate();
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(&title));
        alert.setInformativeText(&NSString::from_str(&text));
        for b in &buttons {
            alert.addButtonWithTitle(&NSString::from_str(b));
        }
        let r = alert.runModal();
        let _ = tx.send((r - NSAlertFirstButtonReturn) as usize);
    });
    shown.ok()?;
    rx.recv().ok()
}
