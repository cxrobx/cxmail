use crate::db;
use crate::db::needs_you::{feedback, MessageRef};
use crate::error::AppError;
use crate::AppState;
use crate::LockExt;
use tauri::State;

#[tauri::command]
pub async fn list_needs_you(
    state: State<'_, AppState>,
) -> Result<Vec<db::action_queue::ActionItem>, AppError> {
    // The classifier and all evidence lookups share a consistent read.
    // Sync may delete or refresh a body while we are constructing the queue.
    let mut conn = state.open_read_conn()?;
    let snapshot = conn.transaction()?;
    db::action_queue::desktop_list(
        &snapshot,
        100,
        // Only `on` lets a stored verdict reach the queue. This is a local
        // table read either way — the queue never makes a network call.
        cxmail_email::email::triage_gate::effective_mode().may_surface(),
    )
}

#[tauri::command]
pub async fn dismiss_needs_you(
    state: State<'_, AppState>,
    account_id: String,
    folder: String,
    uid: u32,
) -> Result<(), AppError> {
    let conn = state.db.safe_lock();
    db::needs_you::dismiss(&conn, &account_id, &folder, uid)
}

/// Dismiss every message behind a collapsed row (repeat alerts, thread
/// siblings). Dismissing only the representative would let the row reappear on
/// the next refresh, represented by its next member.
#[tauri::command]
pub async fn dismiss_needs_you_group(
    state: State<'_, AppState>,
    members: Vec<MessageRef>,
) -> Result<String, AppError> {
    if members.is_empty() {
        return Err(AppError::General("No messages to dismiss".to_string()));
    }
    let mut conn = state.db.safe_lock();
    db::needs_you::dismiss_with_undo(&mut conn, &members)
}

#[tauri::command]
pub async fn restore_needs_you_group(
    state: State<'_, AppState>,
    stamp: String,
) -> Result<(), AppError> {
    db::needs_you::restore_group(&state.db.safe_lock(), &stamp)
}

#[tauri::command]
pub async fn track_personal_promise(
    state: State<'_, AppState>,
    source_id: i64,
    expected: String,
    remind_at: String,
) -> Result<i64, AppError> {
    db::action_queue::track_promise(&mut state.db.safe_lock(), source_id, &expected, &remind_at)
}

#[tauri::command]
pub async fn restore_personal_promise(state: State<'_, AppState>, id: i64) -> Result<(), AppError> {
    // An already-fired reminder should reappear without firing a second time.
    let changed = state.db.safe_lock().execute(
        "UPDATE followup_reminders
         SET status=CASE WHEN datetime(remind_at)<=datetime('now') THEN 'fired' ELSE 'pending' END
         WHERE id=?1 AND status='dismissed' AND sent_message_id LIKE 'cxmail:promise:%'",
        [id],
    )?;
    if changed != 1 {
        return Err(AppError::NotFound("This reminder is no longer available.".into()));
    }
    Ok(())
}

#[tauri::command]
pub async fn mark_needs_you(
    state: State<'_, AppState>,
    members: Vec<MessageRef>,
    kind: feedback::Kind,
) -> Result<String, AppError> {
    let use_triage = cxmail_email::email::triage_gate::effective_mode().may_surface();
    feedback::record(&mut state.db.safe_lock(), &members, kind, use_triage)
}

#[tauri::command]
pub async fn restore_needs_you_mark(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    feedback::restore(&state.db.safe_lock(), &id)
}

#[tauri::command]
pub async fn needs_you_history(state: State<'_, AppState>) -> Result<feedback::History, AppError> {
    let mut conn = state.open_read_conn()?;
    let snapshot = conn.transaction()?;
    feedback::history(&snapshot)
}

#[tauri::command]
pub async fn decide_needs_you_rule(
    state: State<'_, AppState>,
    account_id: String,
    sender: String,
    subject: String,
    decision: feedback::Decision,
) -> Result<(), AppError> {
    feedback::decide(&mut state.db.safe_lock(), &account_id, &sender, &subject, decision)
}
