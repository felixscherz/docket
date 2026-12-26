//! macOS's notifications and the window, for the rules in `docket_app::notify` (docs/specs/app.md, "Notifications").

use block2::RcBlock;
use docket_app::notify::{self, Kind, Mac, Note, Notifier, Page};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread};
use objc2_foundation::{NSActivityOptions, NSArray, NSError, NSProcessInfo, NSString};
use objc2_user_notifications::*;
use serde_json::{json, Value};
use std::ptr::NonNull;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long macOS or the page may take to answer. Most of the second an offer has is left.
const ANSWER: Duration = Duration::from_millis(250);

/// Whether this runs from an app's bundle. Outside one, as from Cargo's target folder, asking for macOS's
/// notifications ends the process.
pub fn bundled() -> bool {
    docket::instance::this_binary().is_ok_and(|b| {
        b.parent().is_some_and(|d| d.ends_with("Contents/MacOS"))
            && b.ancestors()
                .nth(3)
                .is_some_and(|a| a.extension().is_some_and(|e| e == "app"))
    })
}

fn center() -> Retained<UNUserNotificationCenter> {
    UNUserNotificationCenter::currentNotificationCenter()
}

/// The notifier, and the clicks that came before it was there.
static CLICKS: Mutex<(Option<Arc<Notifier>>, Vec<String>)> = Mutex::new((None, Vec::new()));

fn clicked(id: String) {
    let mut c = CLICKS.lock().unwrap_or_else(|e| e.into_inner());
    match c.0.clone() {
        Some(n) => {
            drop(c);
            n.clicked(&id);
        }
        None => c.1.push(id),
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Also while the app is in front: the notifier leaves out what I look at.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((
                UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,
            ));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn respond(
            &self,
            _: &UNUserNotificationCenter,
            r: &UNNotificationResponse,
            done: &block2::DynBlock<dyn Fn()>,
        ) {
            clicked(r.notification().request().identifier().to_string());
            done.call(());
        }
    }
);

/// Take clicks on notifications. Called before the app finishes launching, so that the click that opened it arrives.
pub fn take_clicks() {
    if !bundled() {
        return;
    }
    let d: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
    center().setDelegate(Some(ProtocolObject::from_ref(&*d)));
    // The centre does not keep it.
    std::mem::forget(d);
}

/// Ask for the permission, which macOS does only the first time, and start taking events.
pub fn start() {
    if bundled() {
        center().requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Badge,
            &RcBlock::new(|ok: objc2::runtime::Bool, _: *mut NSError| {
                eprintln!("docket: notifications allowed: {}", ok.as_bool());
            }),
        );
        // macOS slows an app without a window down, and an offer waits only a second.
        std::mem::forget(
            NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                &NSString::from_str("showing notifications of docket's sessions"),
            ),
        );
    }
    let n = notify::run(Arc::new(Window));
    let mut c = CLICKS.lock().unwrap_or_else(|e| e.into_inner());
    c.0 = Some(n.clone());
    let before = std::mem::take(&mut c.1);
    drop(c);
    for id in before {
        n.clicked(&id);
    }
}

/// docket's notifications in the system's settings.
pub fn open_settings() {
    let _ = std::process::Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=dev.docket.app")
        .spawn();
}

/// Run a script in docket's page and wait for its value; none when the window shows another page.
fn eval(js: String) -> Option<Value> {
    let w = crate::window()?;
    if !w
        .url()
        .is_ok_and(|u| u.as_str().starts_with(&crate::shared().origin))
    {
        return None;
    }
    let (tx, rx) = channel();
    w.eval_with_callback(js, move |v| {
        let _ = tx.send(v);
    })
    .ok()?;
    serde_json::from_str(&rx.recv_timeout(ANSWER).ok()?).ok()
}

struct Window;

impl Mac for Window {
    fn permission(&self) -> Option<bool> {
        if !bundled() {
            return None;
        }
        let (tx, rx) = channel();
        center().getNotificationSettingsWithCompletionHandler(&RcBlock::new(
            move |s: NonNull<UNNotificationSettings>| {
                let s = unsafe { s.as_ref() }.authorizationStatus();
                let _ = tx.send(
                    s == UNAuthorizationStatus::Authorized
                        || s == UNAuthorizationStatus::Provisional,
                );
            },
        ));
        rx.recv_timeout(ANSWER).ok()
    }

    fn show(&self, n: &Note) -> bool {
        let c = UNMutableNotificationContent::new();
        c.setTitle(&NSString::from_str(&n.title));
        c.setBody(&NSString::from_str(&n.body));
        // Read again by `delivered` after a restart.
        c.setCategoryIdentifier(&NSString::from_str(n.kind.as_str()));
        let r = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&n.id),
            &c,
            None,
        );
        let (tx, rx) = channel();
        center().addNotificationRequest_withCompletionHandler(
            &r,
            Some(&RcBlock::new(move |e: *mut NSError| {
                let e = unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string());
                if let Some(e) = &e {
                    eprintln!("docket: a notification was refused: {e}");
                }
                let _ = tx.send(e.is_none());
            })),
        );
        // Without an answer it was most likely shown; saying otherwise would show it twice.
        rx.recv_timeout(ANSWER).unwrap_or(true)
    }

    fn withdraw(&self, ids: &[String]) {
        if !bundled() {
            return;
        }
        let ids: Vec<_> = ids.iter().map(|i| NSString::from_str(i)).collect();
        center().removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&ids));
    }

    fn delivered(&self) -> Vec<Note> {
        if !bundled() {
            return Vec::new();
        }
        let (tx, rx) = channel();
        center().getDeliveredNotificationsWithCompletionHandler(&RcBlock::new(
            move |a: NonNull<NSArray<UNNotification>>| {
                let notes: Vec<Note> = unsafe { a.as_ref() }
                    .iter()
                    .map(|n| {
                        let (r, c) = (n.request(), n.request().content());
                        Note {
                            id: r.identifier().to_string(),
                            kind: Kind::parse(&c.categoryIdentifier().to_string()),
                            title: c.title().to_string(),
                            body: c.body().to_string(),
                        }
                    })
                    .collect();
                let _ = tx.send(notes);
            },
        ));
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
    }

    fn page(&self, permission: Option<bool>) -> Option<Page> {
        let v = eval(format!(
            "window.docketApp && window.docketApp.state ? window.docketApp.state({}) : null",
            json!(permission)
        ))?;
        let focused = crate::window()
            .is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false));
        notify::page_of(&v, focused)
    }

    fn open(&self, session: Option<&str>) -> bool {
        eval(format!(
            "window.docketApp && window.docketApp.open ? (window.docketApp.open({}), true) : false",
            json!(session)
        )) == Some(json!(true))
    }

    fn badge(&self, n: u64) {
        if let Some(w) = crate::window() {
            let _ = w.set_badge_count((n > 0).then_some(n as i64));
        }
    }

    fn front(&self) {
        crate::show(&crate::shared().app);
    }
}

/// Press a shortcut as [`docket_app::Shortcut::keys`] has it, on a US keyboard, and give it to the menu alone: whether
/// an item took it. For the tests.
pub fn press(keys: &str) -> bool {
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    let mtm = objc2::MainThreadMarker::new().expect("the main thread");
    let shift = keys.contains("Shift+");
    let key = keys.rsplit('+').next().unwrap_or_default().to_lowercase();
    // Without the other modifiers, a key still has its Shift.
    let (typed, code) = match (key.as_str(), shift) {
        ("[", true) => ("{", 33),
        ("]", true) => ("}", 30),
        ("t", true) => ("T", 17),
        ("w", true) => ("W", 13),
        ("t", false) => ("t", 17),
        ("w", false) => ("w", 13),
        ("k", false) => ("k", 40),
        ("j", false) => ("j", 38),
        ("0", false) => ("0", 29),
        ("1", false) => ("1", 18),
        ("2", false) => ("2", 19),
        ("3", false) => ("3", 20),
        ("4", false) => ("4", 21),
        ("5", false) => ("5", 23),
        ("6", false) => ("6", 22),
        ("7", false) => ("7", 26),
        ("8", false) => ("8", 28),
        ("9", false) => ("9", 25),
        _ => panic!("no key code for {keys}"),
    };
    let mut flags = NSEventModifierFlags::Command;
    if shift {
        flags |= NSEventModifierFlags::Shift;
    }
    let typed = NSString::from_str(typed);
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        objc2_foundation::NSPoint::new(0., 0.),
        flags,
        0.,
        0,
        None,
        &typed,
        &typed,
        false,
        code,
    );
    match (NSApplication::sharedApplication(mtm).mainMenu(), event) {
        (Some(menu), Some(event)) => menu.performKeyEquivalent(&event),
        _ => false,
    }
}
