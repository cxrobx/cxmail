//! FALLBACK blur, used only via `glass_macos::install_fallback_once` when `glass_macos`'s private
//! blur symbol is missing; without any blur, a window at `--alpha-pane: 0.25` is illegible.
//! CSS `backdrop-filter` can't do this: it only blurs the page, never what is behind the window.
//! The tint is the frontend's `--alpha-*` tokens (`globals.css`).
//! Main-thread-only (gotcha #20). See gotcha #52 for the cxmail specifics.

#[cfg(target_os = "macos")]
use tauri::WebviewWindow;

/// Install the material behind the main window's webview.
///
/// **At most once per window.** Every call inserts another effect view, and
/// stacked views compound the tint; `glass_macos::install_fallback_once` owns
/// that guarantee. It is never re-applied on a theme change either:
/// `UnderWindowBackground` derives its light/dark rendering from the window's
/// `NSAppearance`, which `appearance_macos` pins to follow the UI theme, so the
/// theme toggle moves it for free.
///
/// Nor is it removed at zero transparency: `glass_macos` makes the window
/// opaque there and the panes cover it completely, and under Reduce
/// Transparency the material goes opaque on its own.
///
/// Failure is logged, never fatal. A window with no blur is a cosmetic
/// degradation; the app is entirely usable, and on a Mac too old for the
/// material this is the correct outcome rather than a failed launch.
#[cfg(target_os = "macos")]
pub fn apply(window: &WebviewWindow) {
    use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial, NSVisualEffectState};

    // `UnderWindowBackground` is AppKit's full-window material; `HudWindow` reads flatter and
    // darker on a large window.
    // `Active`, because following window focus drops the blur to flat grey while you work
    // elsewhere.
    // Radius `None`: the NSWindow already clips corners, and a mismatched radius leaves a hairline
    // of desktop at each corner.
    match apply_vibrancy(
        window,
        NSVisualEffectMaterial::UnderWindowBackground,
        Some(NSVisualEffectState::Active),
        None,
    ) {
        Ok(()) => log::info!("vibrancy: UnderWindowBackground applied"),
        Err(e) => log::warn!("vibrancy: not applied ({e}); window stays opaque"),
    }
}
