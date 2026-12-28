use super::campaign_host::{configured, elsewhere, require_local};
use crate::db;
use crate::db::campaigns::{
    AddRecipientsResult, CampaignApproval, CampaignDetail, CampaignPreview,
    CampaignSidebarSummary, CampaignSummary, CreateCampaignInput, RecipientInput, Reviewed, Suppression,
    UpdateCampaignInput,
};
use crate::error::AppError;
use crate::{AppState, LockExt};
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

pub(crate) fn validate_non_empty_id(field: &str, value: &str) -> Result<String, AppError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(AppError::General(format!("{field} is invalid")));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn validate_sha256(field: &str, value: &str) -> Result<String, AppError> {
    let trimmed = value.trim().to_ascii_lowercase();
    if trimmed.len() != 64 || !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::General(format!(
            "{field} must be a 64-character hex SHA-256 fingerprint"
        )));
    }
    Ok(trimmed)
}

#[tauri::command]
pub async fn list_campaigns(
    state: State<'_, AppState>,
    status_filter: Option<String>,
) -> Result<Vec<CampaignSummary>, AppError> {
    let filter = status_filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(st) = filter {
        if !matches!(
            st,
            "draft" | "approved" | "sending" | "paused" | "completed" | "stopped"
        ) {
            return Err(AppError::General(format!("invalid campaign status filter: {st}")));
        }
    }
    if let Some(host) = elsewhere(&state)? {
        let query: Vec<_> = filter.map(|st| ("status", st)).into_iter().collect();
        return host.get("/api/campaigns", &query).await;
    }
    let conn = state.open_read_conn()?;
    db::campaigns::list_campaigns(&conn, filter)
}

#[tauri::command]
pub async fn get_campaign_detail(
    state: State<'_, AppState>,
    campaign_id: String,
) -> Result<CampaignDetail, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    if let Some(host) = elsewhere(&state)? {
        return host.get("/api/campaign", &[("id", &id)]).await;
    }
    let conn = state.open_read_conn()?;
    db::campaigns::get_campaign_detail(&conn, &id)?
        .ok_or_else(|| AppError::General(format!("campaign '{id}' not found")))
}

#[tauri::command]
pub async fn campaign_reply_context(
    state: State<'_, AppState>,
    campaign_id: String,
    recipient_id: i64,
) -> Result<db::campaigns::reply_context::ReplyContext, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    if recipient_id <= 0 {
        return Err(AppError::General("Invalid campaign recipient".into()));
    }
    require_local(&state)?;
    let mut conn = state.open_read_conn()?;
    let tx = conn.transaction()?;
    db::campaigns::reply_context::get(&tx, &id, recipient_id)
}

#[tauri::command]
pub async fn get_campaign_sidebar_summary(
    state: State<'_, AppState>,
) -> Result<CampaignSidebarSummary, AppError> {
    if let Some(host) = elsewhere(&state)? {
        let all: Vec<CampaignSummary> = host.get("/api/campaigns", &[]).await?;
        return Ok(db::campaigns::summarize(&all));
    }
    let conn = state.open_read_conn()?;
    db::campaigns::sidebar_summary(&conn)
}

#[tauri::command]
pub async fn preview_campaign(
    state: State<'_, AppState>,
    campaign_id: String,
    sample_count: Option<usize>,
) -> Result<CampaignPreview, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    let count = sample_count.unwrap_or(3).clamp(1, 25);
    if let Some(host) = elsewhere(&state)? {
        return host
            .get("/api/campaign-preview", &[("id", &id), ("samples", &count.to_string())])
            .await;
    }
    // One snapshot: an edit between the samples and the fingerprints would let
    // someone approve text they never saw.
    let mut conn = state.open_read_conn()?;
    let tx = conn.transaction()?;
    let mut preview = db::campaigns::preview_campaign(&tx, &id, count, None)?;
    crate::mcp_remote_campaigns::hold_unapplied_wording(&tx, &mut preview)?;
    Ok(preview)
}

#[tauri::command]
pub async fn create_campaign(
    app: AppHandle,
    state: State<'_, AppState>,
    input: CreateCampaignInput,
) -> Result<CampaignDetail, AppError> {
    require_local(&state)?;
    let detail = {
        let conn = state.db.safe_lock();
        db::campaigns::create_campaign(&conn, input, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(detail)
}

#[tauri::command]
pub async fn update_campaign(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    input: UpdateCampaignInput,
) -> Result<CampaignDetail, AppError> {
    require_local(&state)?;
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    let detail = {
        let conn = state.db.safe_lock();
        db::campaigns::update_campaign(&conn, &id, input, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(detail)
}

#[tauri::command]
pub async fn add_campaign_recipients(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    recipients: Vec<RecipientInput>,
) -> Result<AddRecipientsResult, AppError> {
    require_local(&state)?;
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    if recipients.len() > 10_000 {
        return Err(AppError::General(
            "cannot add more than 10,000 recipients in a single call".into(),
        ));
    }
    let result = {
        let conn = state.db.safe_lock();
        db::campaigns::add_recipients(&conn, &id, &recipients, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(result)
}

#[tauri::command]
pub async fn remove_campaign_recipients(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    emails: Vec<String>,
) -> Result<usize, AppError> {
    require_local(&state)?;
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    if emails.is_empty() {
        return Ok(0);
    }
    let removed = {
        let conn = state.db.safe_lock();
        db::campaigns::remove_recipients(&conn, &id, &emails, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(removed)
}

#[tauri::command]
pub async fn approve_campaign(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    steps_sha256: String,
    list_sha256: String,
    terms_sha256: String,
    review_sha256: Option<String>,
) -> Result<CampaignApproval, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    let steps_fp = validate_sha256("steps_sha256", &steps_sha256)?;
    let list_fp = validate_sha256("list_sha256", &list_sha256)?;
    let terms_fp = validate_sha256("terms_sha256", &terms_sha256)?;
    // A staged plan's approval is also bound to the whole snapshot shown.
    let review = review_sha256.as_deref().map(|r| validate_sha256("review_sha256", r)).transpose()?;

    if let Some(host) = elsewhere(&state)? {
        let mut body = json!({"campaign_id": id, "steps_sha256": steps_fp, "list_sha256": list_fp, "terms_sha256": terms_fp});
        if let Some(review) = review {
            body["review_sha256"] = review.into();
        }
        return host.change(&app, "/api/campaigns/approve", body).await;
    }

    let (approval, summary) = {
        let mut conn = state.db.safe_lock();
        crate::mcp_remote_campaigns::refuse_unapplied_wording(&conn, &id)?;
        let seen = Reviewed {
            steps_sha256: &steps_fp, list_sha256: &list_fp, terms_sha256: &terms_fp, review_sha256: review.as_deref(),
        };
        let approval = db::campaigns::approve_reviewed_campaign(&mut conn, &id, seen, "desktop")?;
        let summary = db::campaigns::get_campaign_summary(&conn, &id)
            .ok()
            .flatten();
        (approval, summary)
    };
    let _ = app.emit("campaigns-changed", ());
    let body = match summary {
        Some(s) => format!(
            "{} — sending from {} ({} eligible, cap {}/day)",
            s.name, s.sender_email, s.counts.eligible, s.daily_cap
        ),
        None => format!("Campaign {} approved from CXMail Desktop", id),
    };
    crate::mcp_remote_campaigns::post_macos_notification("CXMail Campaign Approved", &body);
    Ok(approval)
}

use db::campaigns::edits::{Editor, Save};

fn validate_recipient(recipient_id: i64) -> Result<(), AppError> {
    if recipient_id > 0 {
        return Ok(());
    }
    Err(AppError::General("Invalid campaign recipient".into()))
}

/// One person's email, ready to edit.
#[tauri::command]
pub async fn open_campaign_email(
    state: State<'_, AppState>,
    campaign_id: String,
    recipient_id: i64,
) -> Result<Editor, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    validate_recipient(recipient_id)?;
    if let Some(host) = elsewhere(&state)? {
        let rid = recipient_id.to_string();
        return host.get("/api/campaign-email", &[("id", &id), ("recipient", &rid)]).await;
    }
    let conn = state.open_read_conn()?;
    crate::mcp_remote_campaigns::open_email(&conn, &id, recipient_id)
}

/// Save one person's email. On an approved campaign this approves the new words,
/// bound to what was on screen. Goes through Remote when it is set up, on this
/// Mac too, because Remote runs the owner's check right after.
#[tauri::command]
pub async fn save_campaign_email(
    app: AppHandle,
    state: State<'_, AppState>,
    input: Save,
) -> Result<Editor, AppError> {
    validate_non_empty_id("campaign_id", &input.campaign_id)?;
    validate_recipient(input.recipient_id)?;
    validate_sha256("revision", &input.revision)?;
    if let Some(host) = configured(&state)? {
        let body = json!({
            "campaign_id": input.campaign_id,
            "recipient_id": input.recipient_id,
            "revision": input.revision,
            "parts": input.parts,
        });
        return host.change(&app, "/api/campaigns/edit-email", body).await;
    }
    let editor = {
        let mut conn = state.db.safe_lock();
        crate::mcp_remote_campaigns::save_email(&mut conn, &input, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(editor)
}

/// Keep one email as it is and drop the edit suggested for it.
#[tauri::command]
pub async fn discard_campaign_edit(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    recipient_id: i64,
    revision: String,
) -> Result<Editor, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    validate_recipient(recipient_id)?;
    validate_sha256("revision", &revision)?;
    if let Some(host) = elsewhere(&state)? {
        let body = json!({"campaign_id": id, "recipient_id": recipient_id, "revision": revision});
        return host.change(&app, "/api/campaigns/discard-edit", body).await;
    }
    let editor = {
        let mut conn = state.db.safe_lock();
        crate::mcp_remote_campaigns::discard_edit(&mut conn, &id, recipient_id, &revision, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(editor)
}

/// Leave one person out: they get nothing from this campaign. A person's decision,
/// bound to what was on screen, and no agent can add them back.
#[tauri::command]
pub async fn leave_out_campaign_recipient(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    recipient_id: i64,
    revision: String,
) -> Result<Editor, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    validate_recipient(recipient_id)?;
    validate_sha256("revision", &revision)?;
    if let Some(host) = elsewhere(&state)? {
        let body = json!({"campaign_id": id, "recipient_id": recipient_id, "revision": revision});
        return host.change(&app, "/api/campaigns/leave-out", body).await;
    }
    let editor = {
        let mut conn = state.db.safe_lock();
        crate::mcp_remote_campaigns::leave_out(&mut conn, &id, recipient_id, &revision, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(editor)
}

/// Send one email the check held. A person's decision, bound to the exact words
/// on screen; the campaign's approval and limits still apply.
#[tauri::command]
pub async fn allow_held_campaign_email(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    recipient_id: i64,
    content_sha256: String,
) -> Result<CampaignDetail, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    let sha = validate_sha256("content_sha256", &content_sha256)?;
    if recipient_id <= 0 {
        return Err(AppError::General("Invalid campaign recipient".into()));
    }
    if let Some(host) = elsewhere(&state)? {
        let body = json!({"campaign_id": id, "recipient_id": recipient_id, "content_sha256": sha});
        return host.change(&app, "/api/campaigns/send-anyway", body).await;
    }
    let detail = {
        let mut conn = state.db.safe_lock();
        crate::mcp_remote_campaigns::allow_held(&mut conn, &id, recipient_id, &sha, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(detail)
}

#[tauri::command]
pub async fn resume_campaign(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    steps_sha256: String,
    list_sha256: String,
    terms_sha256: String,
) -> Result<CampaignDetail, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    let steps_fp = validate_sha256("steps_sha256", &steps_sha256)?;
    let list_fp = validate_sha256("list_sha256", &list_sha256)?;
    let terms_fp = validate_sha256("terms_sha256", &terms_sha256)?;
    if let Some(host) = elsewhere(&state)? {
        let body = json!({"campaign_id": id, "steps_sha256": steps_fp, "list_sha256": list_fp, "terms_sha256": terms_fp});
        return host.change(&app, "/api/campaigns/resume", body).await;
    }

    let detail = {
        let mut conn = state.db.safe_lock();
        let seen = Reviewed {
            steps_sha256: &steps_fp, list_sha256: &list_fp, terms_sha256: &terms_fp, review_sha256: None,
        };
        db::campaigns::resume_campaign(&mut conn, &id, seen, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    crate::mcp_remote_campaigns::post_macos_notification(
        "CXMail Campaign Resumed",
        &format!(
            "{} — resumed sending from {}",
            detail.summary.name, detail.summary.sender_email
        ),
    );
    Ok(detail)
}

#[tauri::command]
pub async fn pause_campaign(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    reason: Option<String>,
) -> Result<CampaignDetail, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    let clean_reason = reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("desktop_pause");
    if let Some(host) = elsewhere(&state)? {
        let body = json!({"campaign_id": id, "reason": clean_reason});
        return host.change(&app, "/api/campaigns/pause", body).await;
    }
    let detail = {
        let conn = state.db.safe_lock();
        db::campaigns::pause_campaign(&conn, &id, clean_reason, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(detail)
}

#[tauri::command]
pub async fn stop_campaign(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
) -> Result<CampaignDetail, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    if let Some(host) = elsewhere(&state)? {
        return host.change(&app, "/api/campaigns/stop", json!({"campaign_id": id})).await;
    }
    let detail = {
        let conn = state.db.safe_lock();
        db::campaigns::stop_campaign(&conn, &id, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(detail)
}

/// Delete a campaign that never sent anything. `db::campaigns::delete_campaign`
/// owns the rules (no send rows, not `sending`); a person may delete any such
/// campaign, approved or not.
#[tauri::command]
pub async fn delete_campaign(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
) -> Result<CampaignSummary, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    if let Some(host) = elsewhere(&state)? {
        let mut reply: serde_json::Value =
            host.change(&app, "/api/campaigns/delete", json!({"campaign_id": id})).await?;
        return serde_json::from_value(reply["deleted"].take())
            .map_err(|_| AppError::General("Deleted, but the reply was incomplete. Refresh the list.".into()));
    }
    let deleted = {
        let conn = state.db.safe_lock();
        db::campaigns::delete_campaign(&conn, &id, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(deleted)
}

/// Set, move or clear a campaign's planned start date (`YYYY-MM-DD`, local).
/// Desktop is a person, so it may bring the date earlier or clear it; the
/// database applies the rules (see `db::campaigns::set_campaign_start_date`).
#[tauri::command]
pub async fn set_campaign_start_date(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    start_date: Option<String>,
) -> Result<CampaignDetail, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    let date = start_date
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_string);
    if date.as_ref().is_some_and(|d| d.len() != 10) {
        return Err(AppError::General("start_date must look like 2026-12-14".into()));
    }
    if let Some(host) = elsewhere(&state)? {
        let body = json!({"campaign_id": id, "start_date": date});
        return host.change(&app, "/api/campaigns/start-date", body).await;
    }
    let detail = {
        let mut conn = state.db.safe_lock();
        db::campaigns::set_campaign_start_date(&mut conn, &id, date.as_deref(), "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(detail)
}

/// Print or hide the postal address line in one campaign's emails. Desktop is a
/// person; agents have no path to this.
#[tauri::command]
pub async fn set_campaign_show_postal_address(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    show: bool,
) -> Result<CampaignDetail, AppError> {
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    if let Some(host) = elsewhere(&state)? {
        let body = json!({"campaign_id": id, "show": show});
        return host.change(&app, "/api/campaigns/mailing-address", body).await;
    }
    let detail = {
        let mut conn = state.db.safe_lock();
        db::campaigns::set_campaign_show_postal_address(&mut conn, &id, show, "desktop")?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(detail)
}

#[tauri::command]
pub async fn set_account_campaign_sender(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
    enabled: bool,
) -> Result<usize, AppError> {
    require_local(&state)?;
    let id = validate_non_empty_id("account_id", &account_id)?;
    let paused = {
        let conn = state.db.safe_lock();
        db::accounts::set_campaign_sender(
            &conn,
            db::accounts::CampaignSenderAccount::Id(&id),
            enabled,
            db::accounts::CampaignSenderActor::Desktop,
        )?
        .paused_campaigns
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(paused)
}

#[tauri::command]
pub async fn get_campaign_protected_sender_domains(
    state: State<'_, AppState>,
) -> Result<String, AppError> {
    db::campaigns::protected_sender_domains(&state.open_read_conn()?)
}

#[tauri::command]
pub async fn set_campaign_protected_sender_domains(
    state: State<'_, AppState>,
    domains: String,
) -> Result<String, AppError> {
    require_local(&state)?;
    db::campaigns::set_protected_sender_domains(&state.db.safe_lock(), &domains)
}

#[tauri::command]
pub async fn get_campaign_postal_address(
    state: State<'_, AppState>,
) -> Result<Option<String>, AppError> {
    let conn = state.open_read_conn()?;
    db::campaigns::get_postal_address(&conn)
}

#[tauri::command]
pub async fn set_campaign_postal_address(
    app: AppHandle,
    state: State<'_, AppState>,
    address: String,
) -> Result<(), AppError> {
    require_local(&state)?;
    if address.len() > 500 {
        return Err(AppError::General(
            "postal address must be 500 characters or fewer".into(),
        ));
    }
    {
        let conn = state.db.safe_lock();
        db::campaigns::set_postal_address(&conn, &address)?;
    }
    let _ = app.emit("campaigns-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn list_suppressions(
    state: State<'_, AppState>,
    query: Option<String>,
) -> Result<Vec<Suppression>, AppError> {
    let conn = state.open_read_conn()?;
    db::campaigns::list_suppressions(&conn, query.as_deref())
}

#[tauri::command]
pub async fn add_suppression(
    app: AppHandle,
    state: State<'_, AppState>,
    target: String,
    reason: Option<String>,
) -> Result<Suppression, AppError> {
    require_local(&state)?;
    let clean_target = target.trim();
    if clean_target.is_empty() || clean_target.len() > 254 {
        return Err(AppError::General("suppression target is invalid".into()));
    }
    let entry = {
        let conn = state.db.safe_lock();
        db::campaigns::add_suppression(&conn, clean_target, "manual", reason.as_deref())?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(entry)
}

#[tauri::command]
pub async fn remove_suppression(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
) -> Result<bool, AppError> {
    require_local(&state)?;
    if id <= 0 {
        return Err(AppError::General("suppression id must be positive".into()));
    }
    let removed = {
        let conn = state.db.safe_lock();
        db::campaigns::remove_suppression(&conn, id)?
    };
    let _ = app.emit("campaigns-changed", ());
    Ok(removed)
}

/// Only a local review can replace pending copy. This always invalidates approval.
#[tauri::command]
pub async fn stage_campaign_experiment(
    app: AppHandle,
    state: State<'_, AppState>,
    plan: db::campaigns::studio::Plan,
    steps_sha256: String,
    list_sha256: String,
) -> Result<(), AppError> {
    require_local(&state)?;
    db::campaigns::studio::stage(
        &mut state.db.safe_lock(), plan,
        &validate_sha256("steps", &steps_sha256)?,
        &validate_sha256("list", &list_sha256)?,
    )?;
    let _ = app.emit("campaigns-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn record_campaign_outcome(
    app: AppHandle,
    state: State<'_, AppState>,
    campaign_id: String,
    recipient_id: i64,
    kind: String,
    value: String,
) -> Result<(), AppError> {
    require_local(&state)?;
    db::campaigns::studio::record(&state.db.safe_lock(), &campaign_id, recipient_id, &kind, &value)?;
    let _ = app.emit("campaigns-changed", ());
    Ok(())
}

/// The local planner can offer a file for review but never stage it automatically.
#[tauri::command]
pub async fn campaign_plan_file(
    state: State<'_, AppState>,
    campaign_id: String,
) -> Result<Option<String>, AppError> {
    require_local(&state)?;
    let id = validate_non_empty_id("campaign_id", &campaign_id)?;
    if !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Ok(None);
    }
    let conn = state.open_read_conn()?;
    if db::campaigns::get_campaign_summary(&conn, &id)?.is_none() {
        return Ok(None);
    }
    let Some(home) = std::env::var_os("HOME") else { return Ok(None) };
    let path = std::path::PathBuf::from(home)
        .join("Library/Application Support/CXMail Outreach")
        .join(format!("{id}.json"));
    if !path.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() <= 8_000_000) {
        return Ok(None);
    }
    let data = std::fs::read_to_string(path).map_err(|_| AppError::General("Cannot read plan".into()))?;
    let plan: db::campaigns::studio::Plan = serde_json::from_str(&data)
        .map_err(|_| AppError::General("Invalid experiment file".into()))?;
    Ok((plan.campaign_id == id).then_some(data))
}
