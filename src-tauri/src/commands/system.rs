//! Set CXMail as default mail client through a Launch Services binding; `CFBundleURLTypes` only
//! makes it a
//! candidate.
//! `set_as_default_mail_client()` returning `true` means requested, not necessarily applied (macOS
//! 26.4+ may
//! prompt; sandboxed builds can't).

const BUNDLE_ID: &str = "com.cxmail.app";

#[cfg(target_os = "macos")]
mod imp {
    use super::BUNDLE_ID;
    use objc2::rc::Retained;
    use objc2_foundation::NSString;

    // CoreFoundation / Launch Services opaque pointer + status types.
    type CFStringRef = *const std::ffi::c_void;
    type OSStatus = i32;

    #[link(name = "CoreServices", kind = "framework")]
    extern "C" {
        fn LSSetDefaultHandlerForURLScheme(
            in_url_scheme: CFStringRef,
            in_handler_bundle_id: CFStringRef,
        ) -> OSStatus;
        fn LSCopyDefaultHandlerForURLScheme(in_url_scheme: CFStringRef) -> CFStringRef;
    }

    /// `NSString` is toll-free bridged to `CFString`, so an `NSString` pointer is
    /// a valid `CFStringRef`. Caller must keep `s` alive across the FFI call.
    fn cfstr(s: &NSString) -> CFStringRef {
        (s as *const NSString).cast()
    }

    pub fn set_default() -> bool {
        let scheme = NSString::from_str("mailto");
        let bundle = NSString::from_str(BUNDLE_ID);
        // noErr == 0
        unsafe { LSSetDefaultHandlerForURLScheme(cfstr(&scheme), cfstr(&bundle)) == 0 }
    }

    pub fn is_default() -> bool {
        let scheme = NSString::from_str("mailto");
        let raw = unsafe { LSCopyDefaultHandlerForURLScheme(cfstr(&scheme)) };
        if raw.is_null() {
            return false;
        }
        // LSCopy… returns a +1 reference; `Retained::from_raw` adopts that
        // ownership and releases it on drop (CFString ⇄ NSString toll-free).
        let current = unsafe { Retained::from_raw(raw as *mut NSString) };
        match current {
            Some(s) => s.to_string().eq_ignore_ascii_case(BUNDLE_ID),
            None => false,
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub fn set_default() -> bool {
        false
    }
    pub fn is_default() -> bool {
        false
    }
}

/// Plain-Rust entry points so the tray menu handler (which isn't a Tauri
/// command) can reuse the same logic as the IPC commands below.
pub fn set_default_native() -> bool {
    imp::set_default()
}

pub fn is_default_native() -> bool {
    imp::is_default()
}

/// Request that CXMail become the default `mailto:` handler. Returns whether
/// Launch Services accepted the request (see the contract note at module top).
#[tauri::command]
pub fn set_as_default_mail_client() -> bool {
    let ok = set_default_native();
    log::info!("set_as_default_mail_client requested → {ok}");
    ok
}

/// Whether CXMail is currently the default `mailto:` handler.
#[tauri::command]
pub fn is_default_mail_client() -> bool {
    is_default_native()
}

// Release builds have no DevTools (gotcha #19), so route user-visible frontend failures here into
// ~/Library/Logs/com.cxmail.app/CXMail.log.

/// Log a frontend failure (`scope` is a call-site tag). Deliberately not `Result`: logging must
/// never add a
/// failure path.
#[tauri::command]
pub fn log_client_error(scope: String, message: String) {
    // Truncate rather than trust the frontend with the log file's size: this is
    // reachable from the webview and an error string can carry a whole payload.
    const MAX: usize = 2000;
    let mut message = message;
    if message.len() > MAX {
        message.truncate(MAX);
        message.push_str("… (truncated)");
    }
    log::warn!("[client:{scope}] {message}");
}

// Adds the **main-thread hop** for `appearance_macos`: commands run on Tokio workers and
// `setAppearance:` is
// main-thread only (gotcha #20).

/// Set native chrome on theme change and on mount (`.setup()` pinned it dark). `dark: None` unpins,
/// so chrome and
/// `prefers-color-scheme` follow macOS (see `appearance_macos`).
#[tauri::command]
pub async fn set_native_appearance(
    app: tauri::AppHandle,
    dark: Option<bool>,
) -> Result<(), crate::error::AppError> {
    #[cfg(target_os = "macos")]
    {
        // `run_on_main_thread` returns as soon as the closure is *queued*, not
        // when it completes. That is fine here: a fire-and-forget visual change
        // with no return value, and the frontend has already repainted.
        app.run_on_main_thread(move || {
            crate::appearance_macos::set_appearance(dark);
        })
        .map_err(|e| {
            crate::error::AppError::General(format!(
                "could not reach the main thread to set appearance: {e}"
            ))
        })?;
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, dark);
    }

    Ok(())
}
