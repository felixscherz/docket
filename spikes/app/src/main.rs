//! Spike: docket as a Mac app (docs/spikes/app.md). It connects to `dk serve` or starts it, shows the page of
//! `dk-web` in a window, and shows native notifications that lead to a session.
//! Everything is logged to `$DOCKET_STATE_DIR/app-spike.log`; `$DOCKET_STATE_DIR/app.sock` takes JSON lines:
//! {"event":…} as a docket handler gets it, or the test commands {"eval":js}, {"key":"w"}, {"close":true}, {"withdraw":id}.
use block2::RcBlock;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, rc::Retained, AnyThread, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
use objc2_foundation::{NSArray, NSError, NSPoint, NSString};
use objc2_user_notifications::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_notification::NotificationExt;

static APP: OnceLock<AppHandle> = OnceLock::new();

fn state() -> PathBuf {
    std::env::var("DOCKET_STATE_DIR").expect("the spike runs only with DOCKET_STATE_DIR").into()
}

fn log(s: impl AsRef<str>) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(state().join("app-spike.log")).unwrap();
    let _ = writeln!(f, "{}", s.as_ref());
}

/// The environment a login shell has, which an app opened from Finder does not.
fn login_env() -> Vec<(String, String)> {
    let shell = std::env::var("SHELL").unwrap_or("/bin/zsh".into());
    let t = Instant::now();
    let out = Command::new(&shell).args(["-l", "-i", "-c", "printf '\\0__env__\\0'; /usr/bin/env -0"])
        .stdin(Stdio::null()).stderr(Stdio::null()).output();
    let bytes = out.map(|o| o.stdout).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes).to_string();
    let vars: Vec<_> = text.split("\0__env__\0").nth(1).unwrap_or("").split('\0')
        .filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
    log(format!("login env from {shell}: {} variables in {:?}", vars.len(), t.elapsed()));
    vars
}

fn connect_or_start() {
    let sock = state().join("dk.sock");
    if UnixStream::connect(&sock).is_ok() {
        log("dk serve: connected to a running one");
        return;
    }
    let mut c = Command::new(std::env::var("DK").unwrap());
    c.arg("serve").envs(login_env()).envs(std::env::vars().filter(|(k, _)| k.starts_with("DOCKET_")))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    unsafe { c.pre_exec(|| { libc::setsid(); Ok(()) }); }
    c.spawn().expect("dk serve");
    for _ in 0..100 {
        if UnixStream::connect(&sock).is_ok() { log("dk serve: started by the app"); return; }
        std::thread::sleep(Duration::from_millis(50));
    }
    log("dk serve: did not start");
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") { let _ = w.show(); let _ = w.set_focus(); }
}

fn eval(js: &str) {
    if let Some(w) = APP.get().and_then(|a| a.get_webview_window("main")) {
        let _ = w.eval_with_callback(js, |r| log(format!("eval: {r}")));
    }
}

/// Open a session's tab: click its row in the sidebar (the real page would offer a function for this).
fn go(session: &str) {
    log(format!("go to {session}"));
    let app = APP.get().unwrap().clone();
    let a = app.clone();
    let _ = app.run_on_main_thread(move || show_window(&a));
    eval(&format!("(() => {{ const r = document.querySelector('[data-testid=\"session-' + {} + '\"]'); r?.click(); return r ? 'opened ' + r.textContent.trim() : 'no row'; }})()", json!(session)));
}

define_class!(
    #[unsafe(super(NSObject))]
    struct Delegate;
    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(&self, _c: &UNUserNotificationCenter, _n: &UNNotification, done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
            done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
        }
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn respond(&self, _c: &UNUserNotificationCenter, r: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
            let id = r.notification().request().identifier().to_string();
            log(format!("UN clicked: {id} action {}", r.actionIdentifier()));
            go(&id);
            done.call(());
        }
    }
);

fn setup_un() {
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let d: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
    center.setDelegate(Some(ProtocolObject::from_ref(&*d)));
    std::mem::forget(d);
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge,
        &RcBlock::new(|ok: Bool, e: *mut NSError| {
            let e = unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string());
            log(format!("UN permission: {} {e:?}", ok.as_bool()));
        }),
    );
}

fn notify_un(id: &str, title: &str, body: &str) {
    let c = UNMutableNotificationContent::new();
    c.setTitle(&NSString::from_str(title));
    c.setBody(&NSString::from_str(body));
    let r = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(id), &c, None);
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&r,
        Some(&RcBlock::new(|e: *mut NSError| {
            log(format!("UN added: {:?}", unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string())));
        })));
}

fn delivered() {
    UNUserNotificationCenter::currentNotificationCenter().getDeliveredNotificationsWithCompletionHandler(
        &RcBlock::new(|a: std::ptr::NonNull<NSArray<UNNotification>>| {
            let ids: Vec<_> = unsafe { a.as_ref() }.iter().map(|n| n.request().identifier().to_string()).collect();
            log(format!("UN delivered: {ids:?}"));
        }));
}

/// A key with ⌘, sent through the application as a real one would be.
fn press(key: String) {
    let _ = APP.get().unwrap().run_on_main_thread(move || {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        let k = NSString::from_str(&key);
        let win = app.windows().iter().next().map(|w| w.windowNumber()).unwrap_or(0);
        if let Some(e) = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown, NSPoint::new(0., 0.), NSEventModifierFlags::Command, 0., win, None, &k, &k, false, 0) {
            app.sendEvent(&e);
        }
    });
}

fn listen(app: AppHandle) {
    let path = state().join("app.sock");
    let _ = std::fs::remove_file(&path);
    for s in UnixListener::bind(&path).unwrap().incoming().flatten() {
        for line in BufReader::new(s).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if let Some(js) = v["eval"].as_str() { eval(js) }
            else if let Some(k) = v["key"].as_str() { press(k.into()) }
            else if v["close"] == true { let _ = app.get_webview_window("main").unwrap().close(); }
            else if let Some(id) = v["withdraw"].as_str() {
                UNUserNotificationCenter::currentNotificationCenter()
                    .removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&[NSString::from_str(id)]));
                std::thread::sleep(Duration::from_millis(500));
                delivered();
            } else if v["delivered"] == true { delivered() }
            else if let Some(ev) = v["event"].as_str() {
                let id = v["session"]["id"].as_str().unwrap_or("none");
                let title = format!("{} needs you", v["space"]["name"].as_str().unwrap_or("docket"));
                log(format!("event {ev} for {id}"));
                notify_un(id, &title, ev);
                if v["plugin"] == true {
                    let r = app.notification().builder().title(format!("{title} (plugin)")).body(ev).extra("session", id).show();
                    log(format!("plugin show: {r:?}"));
                }
            }
        }
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let h = app.handle().clone();
            let _ = APP.set(h.clone());
            log(format!("---- app start; PATH={}", std::env::var("PATH").unwrap_or_default()));
            connect_or_start();
            let mut web = Command::new(std::env::var("DK_WEB").unwrap()).args(["--port", "7799"]).stdout(Stdio::piped()).spawn()?;
            let mut line = String::new();
            BufReader::new(web.stdout.take().unwrap()).read_line(&mut line)?;
            app.manage(std::sync::Mutex::new(web));
            let url = line.trim().trim_start_matches("dk-web on ").to_string();

            let mut tab = SubmenuBuilder::new(app, "Tab")
                .item(&MenuItemBuilder::with_id("close", "Close Tab").accelerator("Cmd+W").build(app)?)
                .item(&MenuItemBuilder::with_id("new", "New Session").accelerator("Cmd+T").build(app)?);
            for n in 1..=9 {
                tab = tab.item(&MenuItemBuilder::with_id(format!("tab{n}"), format!("Tab {n}")).accelerator(format!("Cmd+{n}")).build(app)?);
            }
            let first = SubmenuBuilder::new(app, "docket").quit().build()?;
            let edit = SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?;
            app.set_menu(MenuBuilder::new(app).items(&[&first, &edit, &tab.build()?]).build()?)?;
            app.on_menu_event(|_, e| {
                let id = e.id().0.as_str();
                log(format!("menu {id}"));
                match id {
                    "close" => eval("document.querySelector('.tab.active .x')?.click(), 'closed'"),
                    n if n.starts_with("tab") => eval(&format!("document.querySelectorAll('.tab')[{}]?.click(), 'tab'", n[3..].parse::<usize>().unwrap() - 1)),
                    _ => {}
                }
            });

            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url.parse()?))
                .title("docket (spike)").inner_size(1200., 800.)
                .on_navigation(|u| { log(format!("navigate {}", u.path())); u.host_str() == Some("127.0.0.1") })
                .on_new_window(|u, _| { log(format!("new window for {u}")); tauri::webview::NewWindowResponse::Deny })
                .build()?;
            app.notification().on_action(|a| log(format!("plugin clicked: {a:?}")))?;
            setup_un();
            std::thread::spawn(move || listen(h));
            Ok(())
        })
        // Closing the window hides it, so notifications go on.
        .on_window_event(|w, e| if let tauri::WindowEvent::CloseRequested { api, .. } = e {
            api.prevent_close();
            let _ = w.hide();
            log("window hidden");
        })
        .build(tauri::generate_context!())
        .expect("build")
        .run(|app, e| match e {
            tauri::RunEvent::Reopen { .. } => show_window(app),
            tauri::RunEvent::Exit => {
                let _ = app.state::<std::sync::Mutex<std::process::Child>>().lock().unwrap().kill();
                log("app exit");
            }
            _ => {}
        });
}
