use crate::db;
use crate::error::AppError;
use crate::AppState;
use crate::LockExt;
use std::collections::HashMap;
use tauri::State;

#[tauri::command]
pub async fn get_category_counts(
    state: State<'_, AppState>,
    account_id: Option<String>,
    account_ids: Option<Vec<String>>,
) -> Result<HashMap<String, u32>, AppError> {
    let conn = state.open_read_conn()?;
    match (account_id, account_ids) {
        (Some(id), _) => db::categories::count_unread_by_category(&conn, &id, "INBOX"),
        (_, Some(ids)) if !ids.is_empty() => db::categories::count_unread_by_category_for_accounts(&conn, &ids),
        _ => db::categories::count_unread_by_category_unified(&conn),
    }
}

#[tauri::command]
pub async fn set_message_category(
    state: State<'_, AppState>,
    account_id: String,
    folder: String,
    uid: u32,
    category: String,
) -> Result<(), AppError> {
    set_messages_category(state, account_id, folder, vec![uid], category).await
}

#[tauri::command]
pub async fn set_messages_category(
    state: State<'_, AppState>,
    account_id: String,
    folder: String,
    uids: Vec<u32>,
    category: String,
) -> Result<(), AppError> {
    // Manual actions are evidence, never blanket permission to reroute
    // every sender at this domain across every connected account.
    let mut conn = state.db.safe_lock();
    let tx = conn.transaction()?;
    for uid in uids {
        db::rules::history::record_move(&tx, &account_id, &folder, uid, &category)?;
    }
    tx.commit()?;
    Ok(())
}
