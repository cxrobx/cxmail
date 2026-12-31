//! Blur the desktop behind the window with a radius we choose.
//!
//! # Why this replaced `vibrancy_macos` as the blur
//!
//! `NSVisualEffectView` is not a blur. It is a **material**: a blur radius
//! Apple picked, plus their tint, plus a saturation boost, welded together and
//! exposed as one enum case. You cannot dial any of it. In dark mode
//! `UnderWindowBackground` renders as a flat milky grey that eats both the
//! colour and the shape of whatever is behind the window, so the wallpaper
//! stops reading as a wallpaper and becomes generic smoke. The transparency
//! slider could never recover it, because the slider only moves the tint
//! painted *on top* (`--alpha-*`); the smear underneath was fixed.
//!
//! `CGSSetWindowBackgroundBlurRadius` is the other thing: a plain Gaussian
//! blur of the desktop behind the window, at a radius we pass in, with no
//! material on top at all. The wallpaper keeps its hue and its large shapes,
//! and the pane tokens are then the only thing colouring it. That is the
//! difference between "translucent grey panel" and glass.
//!
//! Two routes that look like they would get there, and don't. Choosing a
//! different `NSVisualEffectMaterial` case: every case bakes in its own tint
//! and radius, and none of them is a plain blur (cxtasks walked all of them).
//! And `backdrop-filter`, which cannot see past the window at all — it blurs
//! the page's backdrop root, not the desktop (gotcha #52).
//!
//! # The catch, stated plainly
//!
//! It is a private WindowServer symbol. It is not in any SDK, Apple never
//! promised it, and it can disappear in an OS update. Two things make that an
//! acceptable trade here rather than a landmine:
//!
//! 1. It is resolved with `dlsym` at runtime, never linked. A missing symbol is
//!    an `Option::None` we can branch on, not a launch-time dyld abort.
//! 2. When it is missing we fall back to `vibrancy_macos` — the material this
//!    app shipped until now. The degradation is "the window looks like last
//!    month", a cosmetic regression nobody loses mail to.
//!
//! The one door this closes is the Mac App Store, and CXMail closed it long
//! ago: it drives Ghostty over Apple Events, installs a LaunchAgent helper, and
//! spawns `agy` as a subprocess. It ships Developer ID direct, and notarization
//! does not inspect for private API use.
//!
//! # Reduce Transparency is ours to honour now
//!
//! `NSVisualEffectView` went opaque on its own when the user turned on
//! **System Settings → Accessibility → Display → Reduce transparency**. A raw
//! CGS blur does not — nothing in the WindowServer path reads that setting — so
//! switching blur source silently drops an accessibility behaviour we used to
//! get for free. `reduce_transparency` reads it and `set_state` refuses glass
//! while it is on, whatever the slider says.
//!
//! It is read live rather than cached at launch, and observed, because it is a
//! toggle someone flips *because they are struggling right now*. A setting that
//! needs an app restart to take effect is one they will conclude is broken.
//!
//! # Main thread
//!
//! Every AppKit call here is main-thread-only (gotcha #20). `.setup()` already
//! runs there; `commands::glass` hops with `run_on_main_thread`.
//!
//! Ported from cxtasks (767a8fb). The launch-flash and corner traps are gotcha
//! #59; CXMail's own radius curve, which is NOT cxtasks', is in `uiStore.ts`.

#![cfg(target_os = "macos")]

use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;
use tauri::{Emitter, Manager, WebviewWindow};

/// Sanity bound against corrupt values, not the design range. The floor isn't 0: "no blur" means
/// not enabling
/// glass.
pub const BLUR_MIN: u8 = 4;
pub const BLUR_MAX: u8 = 64;

/// `dlsym` handle meaning "search every loaded image", which is where the
/// WindowServer symbols live once AppKit has pulled SkyLight in.
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

type CgsConnection = usize;
type SetBlurFn = unsafe extern "C" fn(CgsConnection, c_int, c_int) -> c_int;
type ConnectionFn = unsafe extern "C" fn() -> CgsConnection;

extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// Is the real blur available on this machine?
pub fn is_available() -> bool {
    set_blur_fn().is_some() && cgs_connection().is_some()
}

/// Last frontend request, so a Reduce-Transparency flip is honoured without depending on the
/// webview responding.
#[derive(Clone, Copy)]
struct Desired {
    enabled: bool,
    radius: u8,
    base: (u8, u8, u8),
}

static DESIRED: Mutex<Option<Desired>> = Mutex::new(None);

/// Is Reduce transparency on? Read fresh, since caching applies it only after relaunch. Main thread
/// only.
pub fn reduce_transparency() -> bool {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return false;
        }
        msg_send![workspace, accessibilityDisplayShouldReduceTransparency]
    }
}

/// `DESIRED` is the preference and survives a Reduce-Transparency flip, so turning the setting off
/// restores the user's glass.
pub fn set_state(window: &WebviewWindow, enabled: bool, radius: u8, r: u8, g: u8, b: u8) {
    if let Ok(mut slot) = DESIRED.lock() {
        *slot = Some(Desired { enabled, radius, base: (r, g, b) });
    }
    apply_desired(window);
}

/// Re-apply the stored preference against the current accessibility setting.
/// Called by the observer, and safe before any preference has been stored — a
/// window with nothing requested yet keeps its opaque launch background.
pub fn refresh(window: &WebviewWindow) {
    apply_desired(window);
}

fn apply_desired(window: &WebviewWindow) {
    let Some(desired) = DESIRED.lock().ok().and_then(|slot| *slot) else {
        return;
    };
    let (r, g, b) = desired.base;
    if desired.enabled && !reduce_transparency() {
        enable(window, desired.radius);
    } else {
        disable(window, r, g, b);
    }
}

/// Deliberately not called from `.setup()`: a clear window before first paint shows bare wallpaper
/// (gotcha #59).
/// The frontend calls this after painting.
fn enable(window: &WebviewWindow, radius: u8) {
    let Some(ns_window) = ns_window(window) else {
        log::warn!("glass: no NSWindow; leaving the window opaque");
        return;
    };

    unsafe {
        let _: () = msg_send![ns_window, setOpaque: false];

        // Alpha 0.01, not 0: a fully clear window with a shadow makes AppKit chamfer the corners.
        let clear: *mut AnyObject = msg_send![class!(NSColor), clearColor];
        let nearly_clear: *mut AnyObject = msg_send![clear, colorWithAlphaComponent: 0.01f64];
        let _: () = msg_send![ns_window, setBackgroundColor: nearly_clear];

        // Re-assert the shadow after changing opacity, since AppKit caches the opaque shadow and
        // draws misaligned edges.
        let _: () = msg_send![ns_window, setHasShadow: true];
        let _: () = msg_send![ns_window, invalidateShadow];
    }

    if is_available() {
        apply_radius(window, radius.clamp(BLUR_MIN, BLUR_MAX));
    } else {
        // The fallback material is worse, but with no blur at `--alpha-pane: 0.25` the window is
        // unreadable.
        install_fallback_once(window);
    }
}

/// Install the fallback once: `vibrancy_macos::apply` adds a new view per call and `enable` runs
/// often. It never
/// needs removing.
fn install_fallback_once(window: &WebviewWindow) {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    log::warn!("glass: CGS blur unavailable; falling back to NSVisualEffectView");
    crate::vibrancy_macos::apply(window);
}

/// Zero the radius *before* going opaque, or one frame shows a grey halo.
fn disable(window: &WebviewWindow, r: u8, g: u8, b: u8) {
    apply_radius(window, 0);
    set_launch_background(window, r, g, b);
}

/// Opaque, no blur: the launch and `disable` state. The colour comes from the caller, since only
/// the frontend
/// knows the saved theme.
pub fn set_launch_background(window: &WebviewWindow, r: u8, g: u8, b: u8) {
    let Some(ns_window) = ns_window(window) else {
        return;
    };
    unsafe {
        let color: *mut AnyObject = msg_send![
            class!(NSColor),
            colorWithRed: f64::from(r) / 255.0,
            green: f64::from(g) / 255.0,
            blue: f64::from(b) / 255.0,
            alpha: 1.0f64,
        ];
        let _: () = msg_send![ns_window, setOpaque: true];
        let _: () = msg_send![ns_window, setBackgroundColor: color];
        // Same reason as in `enable`: the shadow path is cached against the
        // opaque-ness, and this is the other edge of that flip.
        let _: () = msg_send![ns_window, invalidateShadow];
    }
}

/// Also store the radius, or a Reduce-Transparency flip restores a stale one. Apply nothing while
/// that setting is
/// on (grey-halo bug).
pub fn set_radius(window: &WebviewWindow, radius: u8) {
    let radius = radius.clamp(BLUR_MIN, BLUR_MAX);
    let mut glass_on = false;
    if let Ok(mut slot) = DESIRED.lock() {
        if let Some(desired) = slot.as_mut() {
            desired.radius = radius;
            glass_on = desired.enabled;
        }
    }
    if glass_on && !reduce_transparency() {
        apply_radius(window, radius);
    }
}

/// The raw call. Takes an unclamped radius so `disable` can pass 0 — the one
/// value outside the public range that means something: it removes the blur
/// region entirely rather than shrinking it.
fn apply_radius(window: &WebviewWindow, radius: u8) {
    let (Some(set_blur), Some(connection)) = (set_blur_fn(), cgs_connection()) else {
        return;
    };
    let Some(ns_window) = ns_window(window) else {
        return;
    };
    // The window number is only assigned once the window is ordered in. A never-shown window
    // reports 0 or negative,
    // which would blur some other window or nothing.
    let number: isize = unsafe { msg_send![ns_window, windowNumber] };
    if number <= 0 {
        log::warn!("glass: window not yet on screen (number {number}); blur skipped");
        return;
    }
    let status = unsafe { set_blur(connection, number as c_int, c_int::from(radius)) };
    if status != 0 {
        // CGError. Logged, not surfaced: the panes still paint, and a window
        // whose blur failed is plainer, not broken.
        log::warn!("glass: CGSSetWindowBackgroundBlurRadius({radius}) returned {status}");
    }
}

/// Resolve the `NSWindow` behind a Tauri window. Null only if the window is
/// gone, which can genuinely happen if this races a close.
fn ns_window(window: &WebviewWindow) -> Option<*mut AnyObject> {
    let ptr = window.ns_window().ok()?;
    (!ptr.is_null()).then(|| ptr.cast())
}

fn set_blur_fn() -> Option<SetBlurFn> {
    static FN: OnceLock<Option<SetBlurFn>> = OnceLock::new();
    *FN.get_or_init(|| dlsym_fn(b"CGSSetWindowBackgroundBlurRadius\0"))
}

/// Two symbol names across OS versions. Resolve once but call every time:
/// `DefaultConnectionForThread` is
/// per-thread.
fn cgs_connection() -> Option<CgsConnection> {
    static FN: OnceLock<Option<ConnectionFn>> = OnceLock::new();
    let function = (*FN.get_or_init(|| {
        dlsym_fn(b"CGSDefaultConnectionForThread\0").or_else(|| dlsym_fn(b"CGSMainConnectionID\0"))
    }))?;
    let connection = unsafe { function() };
    (connection != 0).then_some(connection)
}

/// `transmute_copy` because `T`'s size can't be proven; every instantiation is an `extern "C" fn`.
fn dlsym_fn<T>(symbol: &[u8]) -> Option<T> {
    unsafe {
        let ptr = dlsym(RTLD_DEFAULT, symbol.as_ptr().cast());
        if ptr.is_null() {
            None
        } else {
            Some(std::mem::transmute_copy(&ptr))
        }
    }
}

/// Resolve the main window and hand it to `f`, so `lib.rs` and the command
/// layer stay one-liners and neither repeats the label.
pub fn with_main<F: FnOnce(&WebviewWindow)>(app: &tauri::AppHandle, f: F) {
    match app.get_webview_window("main") {
        Some(window) => f(&window),
        // `tauri.conf.json` sets no label, so it is Tauri's default "main". If
        // that ever changes this warns rather than silently shipping an
        // unblurred window.
        None => log::warn!("glass: no window labelled \"main\"; skipping"),
    }
}

/// The block is deliberately leaked: a dropped `RcBlock` dangles and crashes on the first flip.
/// `queue: nil` keeps
/// it on the main thread.
/// `defaults write` posts no notification: test the live flip with the real System Settings toggle.
pub fn install_accessibility_observer(app: &tauri::AppHandle) {
    let handle = app.clone();
    let block = block2::RcBlock::new(move |_note: *mut AnyObject| {
        // Logged because this is the only externally-triggered path in the
        // module: without it, "never fired" and "fired and did nothing" look
        // identical from the outside.
        let on = reduce_transparency();
        log::info!("glass: reduce transparency -> {on}");
        with_main(&handle, refresh);
        // The panes carry their own alpha, so tell the frontend too; fire-and-forget since the
        // native half already
        // applied.
        let _ = handle.emit("reduce-transparency-changed", on);
    });

    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            log::warn!("glass: no NSWorkspace; Reduce Transparency will need a relaunch");
            return;
        }
        let center: *mut AnyObject = msg_send![workspace, notificationCenter];
        // Spelled out rather than imported: the constant lives in AppKit, which
        // this crate reaches only through raw `msg_send!`. The string is the
        // constant's value, checked against the AppKit headers.
        let name = NSString::from_str("NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification");
        let null = std::ptr::null_mut::<AnyObject>();
        let _token: *mut AnyObject = msg_send![
            center,
            addObserverForName: &*name,
            object: null,
            queue: null,
            usingBlock: &*block,
        ];
    }

    // See the doc comment: the notification centre holds this by pointer.
    std::mem::forget(block);
    log::info!(
        "glass: watching Reduce Transparency (currently {}; CGS blur {})",
        if reduce_transparency() { "on" } else { "off" },
        if is_available() { "available" } else { "MISSING, will fall back" }
    );
}
