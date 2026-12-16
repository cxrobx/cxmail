use crate::db;
use crate::email::smtp;
use crate::error::AppError;
use crate::AppState;
use crate::LockExt;
use tauri::State;

pub use crate::email::scheduling::{ScheduleResult, SourceDraft};

/// Match the companion's ownership lock only for saved drafts. Never hold
/// either the file lock or a SQL transaction while sending via SMTP.
pub(super) fn enqueue<T>(
    state: &AppState,
    account: &str,
    mut source: Option<SourceDraft>,
    write: impl FnOnce(&rusqlite::Connection, Option<&SourceDraft>) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let path = state.db_path.to_string_lossy();
    let _lock = source
        .as_ref()
        .map(|_| cxmail_mcp::outbox::ownership_guard(&path))
        .transpose()?;
    let mut conn = state.db.safe_lock();
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if let Some(ref mut snapshot) = source {
        let phone = cxmail_mcp::outbox::companion(&path)?;
        cxmail_mcp::outbox::validate_source(&tx, phone.as_ref(), account, snapshot)?;
    }
    let result = write(&tx, source.as_ref())?;
    tx.commit()?;
    Ok(result)
}

/// Compose window's Schedule Send. The logic (From resolution, validation, insert)
/// lives in `email::scheduling::schedule_outgoing`, which an approved send
/// proposal also goes through — one writer for `scheduled_emails`.
#[tauri::command]
pub async fn schedule_send(
    state: State<'_, AppState>,
    account_id: String,
    email: smtp::OutgoingEmail,
    send_at: String,
    source_draft: Option<SourceDraft>,
    followup_at: Option<String>,
    hold_if_late: Option<bool>,
) -> Result<ScheduleResult, AppError> {
    validate_when(&send_at)?;
    enqueue(&state, &account_id, source_draft, |tx, source| {
        let result =
            crate::email::scheduling::schedule_outgoing(tx, &account_id, email, &send_at, source)?;
        db::scheduled::set_reminder(tx, result.id, followup_at.as_deref())?;
        if hold_if_late.unwrap_or_default() {
            tx.execute("UPDATE scheduled_emails SET email_json=json_set(email_json,'$.hold_if_late',json('true')) WHERE id=?1 AND status='pending'",[result.id])?;
        }
        Ok(result)
    })
}

#[derive(serde::Serialize)]
pub struct OutboxItem {
    #[serde(flatten)]
    row: db::scheduled::ScheduledRow,
    revision: String,
}

impl From<db::scheduled::ScheduledRow> for OutboxItem {
    fn from(mut row: db::scheduled::ScheduledRow) -> Self {
        // Hash the original payload before projecting only the fields needed
        // by the list. Large attachments never make a round trip via IPC.
        let revision = cxmail_mcp::outbox::revision(&row);
        #[derive(serde::Deserialize, serde::Serialize)]
        struct Preview {
            subject: Option<String>,
            from_email: Option<String>,
            to: Vec<smtp::EmailRecipient>,
            delivery_message_id: Option<String>,
            hold_if_late: Option<bool>,
        }
        row.email_json = serde_json::from_str::<Preview>(&row.email_json)
            .and_then(|value| serde_json::to_string(&value))
            .unwrap_or_default();
        Self { row, revision }
    }
}

#[tauri::command]
pub async fn list_scheduled(state: State<'_, AppState>) -> Result<Vec<OutboxItem>, AppError> {
    db::scheduled::flag_interrupted(&state.db.safe_lock())?;
    let conn = state.open_read_conn()?;
    Ok(db::scheduled::list_outbox(&conn)?
        .into_iter()
        .map(OutboxItem::from)
        .collect())
}

#[cfg(test)]
#[test]
fn outbox_revision_covers_hidden_payload_without_exposing_it() {
    let row=db::scheduled::ScheduledRow{
        id:1,account_id:"a".into(),status:"pending".into(),send_at:"now".into(),created_at:"today".into(), error_message:None,
        email_json:r#"{"to":[{"email":"a@example.org"}],"bcc":[{"email":"hidden@example.org"}],"html_body":"private","attachments":[{"data_base64":"blob"}]}"#.into()
    };
    let item = OutboxItem::from(row.clone());
    assert_eq!(item.revision, cxmail_mcp::outbox::revision(&row));
    let wire = serde_json::to_string(&item).unwrap();
    assert!(wire.contains("a@example.org"));
    for secret in ["hidden@example.org", "private", "blob"] {
        assert!(!wire.contains(secret));
    }
    let mut edit = row;
    edit.email_json = edit.email_json.replace("blob", "other");
    assert_ne!(item.revision, OutboxItem::from(edit).revision);
}

#[tauri::command]
pub async fn save_conflict_copy(
    state: State<'_, AppState>,
    account_id: String,
    email: smtp::OutgoingEmail,
) -> Result<i64, AppError> {
    let account = db::accounts::get_by_id(&state.db.safe_lock(), &account_id)?
        .ok_or_else(|| AppError::NotFound("Account not found".into()))?;
    super::compose::resolve_from(&state, &account, &email)?;
    let json = serde_json::to_string(&email)
        .map_err(|_| AppError::General("Could not retain the local draft.".into()))?;
    db::scheduled::save_conflict(&state.db.safe_lock(), &account_id, &json)
}

#[tauri::command]
pub async fn outbox_summary(state: State<'_, AppState>) -> Result<(usize, bool), AppError> {
    let conn = state.open_read_conn()?;
    let count = conn.query_row(
        "SELECT count(*) FROM scheduled_emails WHERE status!='sent'",
        [],
        |r| r.get(0),
    )?;
    Ok((count, crate::launchd::is_installed()))
}

#[tauri::command]
pub async fn find_sent_copy(
    state: State<'_, AppState>,
    id: i64,
) -> Result<Option<(String, u32)>, AppError> {
    use rusqlite::OptionalExtension;
    let conn = state.open_read_conn()?;
    // Only a same-account Sent record with the exact frozen ID is evidence.
    // A miss says nothing about acceptance (Sent may not have synced yet).
    Ok(conn
        .query_row(
            "SELECT m.folder_name,m.uid FROM scheduled_emails s
         JOIN messages m ON m.account_id=s.account_id
         JOIN folders f ON f.account_id=m.account_id AND f.name=m.folder_name
         WHERE s.id=?1 AND f.folder_type='sent' AND json_valid(s.email_json)
           AND m.message_id IN (json_extract(s.email_json,'$.delivery_message_id'),
             trim(json_extract(s.email_json,'$.delivery_message_id'),'<>')) LIMIT 1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn validate_when(when: &str) -> Result<(), AppError> {
    if !chrono::DateTime::parse_from_rfc3339(when).is_ok_and(|t| t > chrono::Utc::now()) {
        return Err(AppError::General("Choose a future date and time.".into()));
    }
    Ok(())
}

#[tauri::command]
pub async fn recover_send(
    state: State<'_, AppState>,
    id: i64,
) -> Result<(String, smtp::OutgoingEmail), AppError> {
    let row = db::scheduled::get_by_id(&state.db.safe_lock(), id)?
        .filter(|r| matches!(r.status.as_str(), "recovered" | "failed" | "uncertain"))
        .ok_or_else(|| AppError::NotFound("This delivery is no longer recoverable.".into()))?;
    let mut email: smtp::OutgoingEmail = serde_json::from_str(&row.email_json)
        .map_err(|_| AppError::General("Could not read the saved message.".into()))?;
    email.html_body =
        std::panic::catch_unwind(|| crate::email::parser::sanitize_html(&email.html_body))
            .map_err(|_| AppError::General("Could not safely reopen the message.".into()))?;
    Ok((row.account_id, email))
}

#[tauri::command]
pub async fn dismiss_delivery(state: State<'_, AppState>, id: i64) -> Result<(), AppError> {
    db::scheduled::dismiss(&state.db.safe_lock(), id)
}

// The webview supplies its snapshot only for comparison. Send the stored
// record, and compare again in the conditional write in case it just changed.
fn reviewed_row(
    state: &AppState,
    id: i64,
    revision: &str,
) -> Result<db::scheduled::ScheduledRow, AppError> {
    db::scheduled::get_by_id(&state.db.safe_lock(), id)?
        .filter(|row| row.status == "pending" && cxmail_mcp::outbox::revision(row) == revision)
        .ok_or_else(|| AppError::NotFound("Schedule changed or is no longer pending".into()))
}

#[tauri::command]
pub async fn cancel_scheduled(
    state: State<'_, AppState>,
    id: i64,
    revision: String,
) -> Result<(), AppError> {
    let row = reviewed_row(&state, id, &revision)?;
    db::scheduled::cancel(&state.db.safe_lock(), &row)?;
    log::info!("Cancelled scheduled email {}", id);
    Ok(())
}

#[tauri::command]
pub async fn send_scheduled_now(
    state: State<'_, AppState>,
    id: i64,
    revision: String,
) -> Result<(), AppError> {
    let row = reviewed_row(&state, id, &revision)?;
    if !crate::delivery::deliver_scheduled(&state.db, &row, false).await? {
        return Err(AppError::NotFound(
            "Schedule changed or is no longer pending".into(),
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn edit_scheduled(
    state: State<'_, AppState>,
    id: i64,
    revision: String,
    new_send_at: String,
) -> Result<(), AppError> {
    validate_when(&new_send_at)?;
    let row = reviewed_row(&state, id, &revision)?;
    db::scheduled::update_email(&state.db.safe_lock(), &row, &row.email_json, &new_send_at)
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
        id,
        out.scheduled,
        out.stale,
        out.rejected,
        out.failed
    );
    Ok(out)
}

#[tauri::command]
pub async fn reject_send_proposal(
    state: State<'_, AppState>,
    id: String,
) -> Result<db::send_proposals::Proposal, AppError> {
    proposals::reject(
        &state.db_path.to_string_lossy(),
        &id,
        proposals::Surface::Desktop,
    )
}
