//! Turns on as-you-type spell checking in the WKWebView; HTML `spellcheck="true"` alone is NOT
//! enough there.
//! Sets the `WebContinuousSpellCheckingEnabled` user default (the reliable one, read lazily so
//! setup is early enough) and calls the `_setContinuousSpellCheckingEnabled:` SPI on the live view.
//! The non-underscore selector is NOT implemented by WKWebView.
//! Every selector is sent only behind `respondsToSelector:`. `with_webview` runs on the main
//! thread, as AppKit requires (gotcha #20).

use objc2::runtime::AnyObject;
use objc2::{class, msg_send, sel};
use objc2_foundation::NSString;
use tauri::{AppHandle, Manager};

/// Write the WebKit user defaults that turn on continuous spell + grammar
/// checking for every web view in this process.
fn set_webkit_defaults() {
    unsafe {
        let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        if defaults.is_null() {
            log::warn!("spellcheck_macos: standardUserDefaults was null");
            return;
        }
        for key in [
            "WebContinuousSpellCheckingEnabled",
            "WebGrammarCheckingEnabled",
        ] {
            let ns_key = NSString::from_str(key);
            let _: () = msg_send![defaults, setBool: true, forKey: &*ns_key];
        }
        log::info!("spellcheck_macos: WebKit spell/grammar checking user defaults set");
    }
}

/// Turn on continuous spell + grammar checking for the main window's WKWebView.
/// Best-effort: logs and returns on any missing piece, never panics.
pub fn enable(app: &AppHandle) {
    // Mechanism 1 — independent of the webview, so do it unconditionally first.
    set_webkit_defaults();

    // Mechanism 2 — nudge the already-constructed view via WebKit SPI.
    let Some(window) = app.get_webview_window("main") else {
        log::warn!("spellcheck_macos: no main webview window; relying on user defaults only");
        return;
    };

    let result = window.with_webview(|webview| {
        let wk = webview.inner() as *mut AnyObject;
        if wk.is_null() {
            log::warn!("spellcheck_macos: WKWebView pointer was null");
            return;
        }
        unsafe {
            let responds: bool =
                msg_send![wk, respondsToSelector: sel!(_setContinuousSpellCheckingEnabled:)];
            if responds {
                let _: () = msg_send![wk, _setContinuousSpellCheckingEnabled: true];
                log::info!("spellcheck_macos: continuous spell checking enabled via WebKit SPI");
            } else {
                log::info!(
                    "spellcheck_macos: WKWebView lacks _setContinuousSpellCheckingEnabled: — \
                     relying on the WebContinuousSpellCheckingEnabled user default"
                );
            }

            let responds_grammar: bool =
                msg_send![wk, respondsToSelector: sel!(_setGrammarCheckingEnabled:)];
            if responds_grammar {
                let _: () = msg_send![wk, _setGrammarCheckingEnabled: true];
            }
        }
    });

    if let Err(e) = result {
        log::warn!("spellcheck_macos: with_webview failed: {e}");
    }
}
