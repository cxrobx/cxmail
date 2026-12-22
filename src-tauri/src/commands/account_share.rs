//! Settings → Accounts → Share sign-ins. The window only: nothing here has an MCP
//! or phone counterpart, on purpose (gotcha #74, rule 8).

use tauri::{AppHandle, State};

use crate::account_share::{self, ShareStatus};
use crate::error::AppError;
use crate::AppState;

#[tauri::command]
pub async fn account_share_status(state: State<'_, AppState>) -> Result<ShareStatus, AppError> {
    account_share::status(&state)
}

#[tauri::command]
pub async fn account_share_turn_on(app: AppHandle, check_code: String) -> Result<(), AppError> {
    account_share::turn_on(&app, &check_code).await
}

#[tauri::command]
pub async fn account_share_turn_off(app: AppHandle) -> Result<(), AppError> {
    account_share::turn_off(&app).await
}

#[tauri::command]
pub async fn account_share_send(app: AppHandle, email: String) -> Result<(), AppError> {
    account_share::send(&app, &email)
}
