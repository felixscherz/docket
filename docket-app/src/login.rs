//! Opening the app at login (docs/specs/app.md, "Notifications"): on unless I turn it off in the app's menu.

use objc2_foundation::NSAppleEventManager;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::path::PathBuf;

/// Only the installed app on my own docket: one run from a target folder, or on folders given by variables, would
/// take its place.
pub fn available() -> bool {
    crate::mac::bundled() && docket::instance::current().chosen == docket::instance::Chosen::Default
}

/// Kept while I have it turned off, so that the next start or installation does not turn it on again.
fn off_file() -> PathBuf {
    docket::paths::state_dir().join("app-login-off")
}

fn status() -> SMAppServiceStatus {
    unsafe { SMAppService::mainAppService().status() }
}

pub fn on() -> bool {
    available() && status() == SMAppServiceStatus::Enabled
}

/// Turn it on, unless I turned it off here or in the system's settings.
pub fn settle() {
    let s = status_if_available();
    if s.is_some_and(|s| {
        s != SMAppServiceStatus::Enabled && s != SMAppServiceStatus::RequiresApproval
    }) && !off_file().exists()
    {
        register();
    }
}

fn status_if_available() -> Option<SMAppServiceStatus> {
    available().then(status)
}

fn register() {
    if let Err(e) = unsafe { SMAppService::mainAppService().registerAndReturnError() } {
        eprintln!("docket: cannot open at login: {}", e.localizedDescription());
    }
}

/// The item in the menu.
pub fn turn(on: bool) {
    if !available() {
        return;
    }
    if on {
        let _ = std::fs::remove_file(off_file());
        register();
        // I turned it off in the system's settings, where alone it can be allowed again.
        if status() == SMAppServiceStatus::RequiresApproval {
            unsafe { SMAppService::openSystemSettingsLoginItems() };
        }
    } else {
        let _ = std::fs::write(off_file(), "");
        if let Err(e) = unsafe { SMAppService::mainAppService().unregisterAndReturnError() } {
            eprintln!(
                "docket: cannot stop opening at login: {}",
                e.localizedDescription()
            );
        }
    }
}

/// Whether macOS opened the app as a login item. Says so only while the app finishes launching.
pub fn opened_at_login() -> bool {
    const fn code(s: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*s)
    }
    NSAppleEventManager::sharedAppleEventManager()
        .currentAppleEvent()
        .filter(|e| e.eventID() == code(b"oapp"))
        .and_then(|e| e.paramDescriptorForKeyword(code(b"prdt")))
        .is_some_and(|d| d.enumCodeValue() == code(b"lgit"))
}
