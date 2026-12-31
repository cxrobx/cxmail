//! Pin native appearance to the UI theme: AppKit chrome (menus, sheets, title bar) otherwise
//! follows the system.
//! Under `system` theme, UNPIN (`nil`): `NSApp.appearance` drives `prefers-color-scheme`, so
//! pinning freezes the web `matchMedia` listener.
//! `None` also undoes `tauri.conf.json`'s `"theme": "Dark"` pin.
//!  *Main thread only** (gotcha #20): fine in `.setup()`; commands must use
//! *`AppHandle::run_on_main_thread`.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;

/// Pin dark or light, or follow the system (`None`). Safe before any window exists; main thread
/// only.
pub fn set_appearance(dark: Option<bool>) {
    // Keep the ObjC surface small: an uncaught ObjC exception aborts the process.
    unsafe {
        let ns_app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if ns_app.is_null() {
            log::warn!("appearance: NSApplication unavailable; leaving system appearance");
            return;
        }
        // `nil` is a meaningful argument here, not a failure: it clears the
        // override and hands the app back to the system appearance.
        let appearance: *mut AnyObject = match dark {
            None => std::ptr::null_mut(),
            Some(dark) => {
                // An unknown name to `appearanceNamed:` returns nil, not an exception; the null
                // check below logs a warning.
                let name = if dark {
                    "NSAppearanceNameDarkAqua"
                } else {
                    "NSAppearanceNameAqua"
                };
                let ns_name = NSString::from_str(name);
                let named: *mut AnyObject =
                    msg_send![class!(NSAppearance), appearanceNamed: &*ns_name];
                if named.is_null() {
                    log::warn!("appearance: {name} not found");
                    return;
                }
                named
            }
        };
        let _: () = msg_send![ns_app, setAppearance: appearance];

        // Read it back so the log says what actually took effect rather than
        // what we asked for — and under `None` that is the only way to know
        // which way the system actually resolved.
        let effective: *mut AnyObject = msg_send![ns_app, effectiveAppearance];
        if !effective.is_null() {
            let n: Retained<NSString> = msg_send![effective, name];
            log::info!("appearance: native chrome pinned to {n}");
        }
    }
}
