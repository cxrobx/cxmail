//! Human-only campaign review & control helpers for CXMail Remote.
//!
//! Deliberately NOT MCP tools: `cxmail-mcp remote campaign-*` is invoked by the
//! authenticated Remote web server (`remote/server.py`) over the signed helper
//! binary, and every approval/resume requires the exact `(steps_sha256,
//! list_sha256)` pair shown on screen — the same digest-binding contract as
//! `remote_send.rs`.

use crate::db;
use crate::db::campaigns::{
    CampaignApproval, CampaignDetail, CampaignPreview, CampaignSummary,
};
use crate::error::AppError;
use rusqlite::Connection;
use std::time::Duration;

fn open_db(db_path: &str) -> Result<Connection, AppError> {
    let conn = Connection::open(db_path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    Ok(conn)
}

/// Post a native macOS notification from a headless process (`cxmail-mcp`).
///
/// Arguments are passed via `on run {t, m}` argv rather than interpolated into
/// AppleScript source, so arbitrary campaign names or subjects can never break
/// quoting or inject script syntax. Best-effort and non-blocking.
pub fn post_macos_notification(title: &str, body: &str) {
    if std::env::var("CXMAIL_DISABLE_NOTIFICATIONS")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "on run {t, m}\ndisplay notification m with title t\nend run",
                "--",
                title,
                body,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (title, body);
    }
}

pub fn list_campaigns(
    db_path: &str,
    status: Option<&str>,
) -> Result<Vec<CampaignSummary>, AppError> {
    let conn = open_db(db_path)?;
    db::campaigns::list_campaigns(&conn, status)
}

pub fn detail(db_path: &str, campaign_id: &str) -> Result<CampaignDetail, AppError> {
    let conn = open_db(db_path)?;
    db::campaigns::get_campaign_detail(&conn, campaign_id)?
        .ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))
}

pub fn preview(
    db_path: &str,
    campaign_id: &str,
    sample_count: usize,
) -> Result<CampaignPreview, AppError> {
    let conn = open_db(db_path)?;
    db::campaigns::preview_campaign(&conn, campaign_id, sample_count, None)
}

pub fn approve(
    db_path: &str,
    campaign_id: &str,
    steps_sha256: &str,
    list_sha256: &str,
) -> Result<CampaignApproval, AppError> {
    let mut conn = open_db(db_path)?;
    let approval = db::campaigns::approve_campaign(
        &mut conn,
        campaign_id,
        steps_sha256,
        list_sha256,
        "remote",
    )?;
    let summary = db::campaigns::get_campaign_summary(&conn, campaign_id)
        .ok()
        .flatten();
    let title = "CXMail Campaign Approved (Remote)";
    let body = match summary {
        Some(s) => format!(
            "{} — sending from {} ({} eligible, cap {}/day)",
            s.name, s.sender_email, s.counts.eligible, s.daily_cap
        ),
        None => format!("Campaign {} approved from CXMail Remote", campaign_id),
    };
    post_macos_notification(title, &body);
    Ok(approval)
}

pub fn resume(
    db_path: &str,
    campaign_id: &str,
    steps_sha256: &str,
    list_sha256: &str,
) -> Result<CampaignDetail, AppError> {
    let mut conn = open_db(db_path)?;
    let detail = db::campaigns::resume_campaign(
        &mut conn,
        campaign_id,
        steps_sha256,
        list_sha256,
        "remote",
    )?;
    let title = "CXMail Campaign Resumed (Remote)";
    let body = format!(
        "{} — resumed sending from {}",
        detail.summary.name, detail.summary.sender_email
    );
    post_macos_notification(title, &body);
    Ok(detail)
}

pub fn pause(
    db_path: &str,
    campaign_id: &str,
    reason: Option<&str>,
) -> Result<CampaignDetail, AppError> {
    let conn = open_db(db_path)?;
    db::campaigns::pause_campaign(&conn, campaign_id, reason.unwrap_or("remote_pause"), "remote")
}

pub fn stop(db_path: &str, campaign_id: &str) -> Result<CampaignDetail, AppError> {
    let conn = open_db(db_path)?;
    db::campaigns::stop_campaign(&conn, campaign_id, "remote")
}
