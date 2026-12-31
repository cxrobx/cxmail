//! Frontend control of the window blur (`glass_macos`): `set_window_glass` is state,
//! `set_blur_radius` amount.
//! All hop to the main thread since AppKit requires it (gotcha #20).

use crate::error::AppError;

/// Glass on (with radius) or off (opaque base colour). RGB is required even when enabling, so the
/// colour is always the frontend's.
#[tauri::command]
pub async fn set_window_glass(
    app: tauri::AppHandle,
    enabled: bool,
    radius: u8,
    r: u8,
    g: u8,
    b: u8,
) -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    {
        // Cloned for the closure: `run_on_main_thread` is called ON `app`, so
        // moving the same handle inside would borrow it and move it at once.
        let handle = app.clone();
        app.run_on_main_thread(move || {
            crate::glass_macos::with_main(&handle, |window| {
                crate::glass_macos::set_state(window, enabled, radius, r, g, b);
            });
        })
        .map_err(|e| {
            AppError::General(format!("could not reach the main thread to set glass: {e}"))
        })?;
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, enabled, radius, r, g, b);
    }

    Ok(())
}

/// Change only the blur radius; with glass off `glass_macos::set_radius` just records it.
#[tauri::command]
pub async fn set_blur_radius(app: tauri::AppHandle, radius: u8) -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        app.run_on_main_thread(move || {
            crate::glass_macos::with_main(&handle, |window| {
                crate::glass_macos::set_radius(window, radius);
            });
        })
        .map_err(|e| {
            AppError::General(format!("could not reach the main thread to set blur: {e}"))
        })?;
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, radius);
    }

    Ok(())
}

/// Lets the CSS tint match on first paint; later changes arrive as `reduce-transparency-changed`.
/// WAITS for the main thread: off-main AppKit reads can come back zeroed, silently ignoring the
/// setting (gotcha #20).
#[tauri::command]
pub async fn get_reduce_transparency(app: tauri::AppHandle) -> Result<bool, AppError> {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(crate::glass_macos::reduce_transparency());
        })
        .map_err(|e| {
            AppError::General(format!(
                "could not reach the main thread to read Reduce Transparency: {e}"
            ))
        })?;
        return rx.await.map_err(|_| {
            AppError::General("main thread dropped the Reduce Transparency read".into())
        });
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Ok(false)
    }
}
