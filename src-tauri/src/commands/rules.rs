use crate::db;
use crate::error::AppError;
use crate::AppState;
use crate::LockExt;
use tauri::State;

#[tauri::command]
pub async fn list_mail_rules(
    state: State<'_, AppState>,
) -> Result<Vec<db::rules::MailRule>, AppError> {
    let conn = state.db.safe_lock();
    db::rules::list(&conn)
}

#[tauri::command]
pub async fn create_mail_rule(
    state: State<'_, AppState>,
    rule: db::rules::MailRule,
) -> Result<i64, AppError> {
    let conn = state.db.safe_lock();
    db::rules::validate(&rule)?;
    db::rules::insert(&conn, &rule)
}

#[tauri::command]
pub async fn update_mail_rule(
    state: State<'_, AppState>,
    rule: db::rules::MailRule,
) -> Result<(), AppError> {
    let conn = state.db.safe_lock();
    db::rules::validate(&rule)?;
    db::rules::update(&conn, &rule)
}

#[tauri::command]
pub async fn delete_mail_rule(state: State<'_, AppState>, id: i64) -> Result<(), AppError> {
    let conn = state.db.safe_lock();
    db::rules::delete(&conn, id)
}

use db::rules::history;

#[tauri::command]
pub async fn personal_rules(state: State<'_, AppState>) -> Result<history::Overview, AppError> {
    history::overview(&state.open_read_conn()?)
}

#[tauri::command]
pub async fn preview_personal_rule(
    state: State<'_, AppState>,
    draft: history::Draft,
) -> Result<history::Preview, AppError> {
    history::preview(&state.open_read_conn()?, &draft)
}

#[tauri::command]
pub async fn activate_personal_rule(
    state: State<'_, AppState>,
    draft: history::Draft,
    reviewed_ids: Option<Vec<i64>>,
) -> Result<i64, AppError> {
    history::activate(&mut state.db.safe_lock(), &draft, reviewed_ids)
}

#[tauri::command]
pub async fn dismiss_personal_rule(
    state: State<'_, AppState>,
    draft: history::Draft,
) -> Result<(), AppError> {
    history::dismiss(&mut state.db.safe_lock(), &draft)
}

#[tauri::command]
pub async fn undo_personal_rule(state: State<'_, AppState>, id: i64) -> Result<u32, AppError> {
    history::undo(&mut state.db.safe_lock(), id)
}
