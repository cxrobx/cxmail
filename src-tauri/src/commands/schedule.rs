use crate::db;
use crate::email::smtp;
use crate::error::AppError;
use crate::AppState;
use crate::LockExt;
use tauri::State;

pub use crate::email::scheduling::ScheduleResult;

/// Compose window's Schedule Send. The logic (From resolution, supersede, insert)
/// lives in `email::scheduling::schedule_outgoing`, which an approved send
/// proposal also goes through — one writer for `scheduled_emails`.
#[tauri::command]
pub async fn schedule_send(
    state: State<'_, AppState>,
    account_id: String,
    email: smtp::OutgoingEmail,
    send_at: String,
) -> Result<ScheduleResult, AppError> {
    let conn = state.db.safe_lock();
    crate::email::scheduling::schedule_outgoing(&conn, &account_id, email, &send_at)
}

#[tauri::command]
pub async fn list_scheduled(
    state: State<'_, AppState>,
) -> Result<Vec<db::scheduled::ScheduledRow>, AppError> {
    let conn = state.db.safe_lock();
    db::scheduled::list_pending(&conn)
}

#[tauri::command]
pub async fn cancel_scheduled(
    state: State<'_, AppState>,
    id: i64,
) -> Result<(), AppError> {
    let conn = state.db.safe_lock();
    db::scheduled::delete(&conn, id)?;
    log::info!("Cancelled scheduled email {}", id);
    Ok(())
}

#[tauri::command]
pub async fn edit_scheduled(
    state: State<'_, AppState>,
    id: i64,
    email: smtp::OutgoingEmail,
    send_at: String,
) -> Result<(), AppError> {
    let email_json = serde_json::to_string(&email)
        .map_err(|e| AppError::General(format!("Failed to serialize email: {}", e)))?;

    let conn = state.db.safe_lock();
    db::scheduled::update_email(&conn, id, &email_json, &send_at)?;
    log::info!("Updated scheduled email {} to send at {}", id, send_at);
    Ok(())
}

// ---- Agent-proposed scheduled sends (specs/scheduled-send-proposals.md) ----
//
// The MCP can only PROPOSE (`propose_scheduled_send`). These commands are the
// desktop's human approval surface; CXMail Remote reaches the same functions
// through `cxmail-mcp remote send-proposal-*`.

use crate::mcp_send_proposals as proposals;

#[tauri::command]
pub async fn list_send_proposals(
    state: State<'_, AppState>,
    status: Option<String>,
) -> Result<Vec<db::send_proposals::Proposal>, AppError> {
    let status = match status.as_deref() {
        None | Some("") => None,
        Some(s @ ("pending" | "approved" | "rejected" | "expired")) => Some(s),
        Some(_) => return Err(AppError::General("invalid proposal status filter".into())),
    };
    let db_path = state.db_path.to_string_lossy().into_owned();
    // The review list reads each pending draft live: full text for legacy
    // previews, and a flag on any draft that changed since it was proposed.
    if status == Some("pending") {
        return proposals::list_pending_live(&db_path).await;
    }
    proposals::list(&db_path, status)
}

#[tauri::command]
pub async fn approve_send_proposal(
    state: State<'_, AppState>,
    id: String,
    proposal_sha256: String,
    reject_positions: Vec<i64>,
) -> Result<proposals::ApprovalOutcome, AppError> {
    let out = proposals::approve(
        &state.db_path.to_string_lossy(),
        &id,
        &proposal_sha256,
        &reject_positions,
        proposals::Surface::Desktop,
    )
    .await?;
    log::info!(
        "Send proposal {} approved on desktop: {} scheduled, {} stale, {} rejected, {} failed",
        id, out.scheduled, out.stale, out.rejected, out.failed
    );
    Ok(out)
}

#[tauri::command]
pub async fn reject_send_proposal(
    state: State<'_, AppState>,
    id: String,
) -> Result<db::send_proposals::Proposal, AppError> {
    proposals::reject(&state.db_path.to_string_lossy(), &id, proposals::Surface::Desktop)
}
