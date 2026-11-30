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

// ─── Campaign settings (human-only, like approve) ────────────────────────────
//
// Turning an account into a campaign sender and setting the CAN-SPAM postal
// address were desktop-only in the first cut. The owner runs CXMail on a
// headless Mac mini, so Remote needs them too. Neither sends anything on its
// own (a campaign still needs a fingerprint-bound approval), but both stay off
// the MCP surface and the agent-shell hook denies these subcommands, exactly
// like `campaign-approve`.

#[derive(Debug, serde::Serialize)]
pub struct CampaignSenderAccount {
    pub id: String,
    pub email: String,
    pub display_name: Option<String>,
    pub campaign_sender: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct CampaignSettings {
    pub postal_address: Option<String>,
    pub accounts: Vec<CampaignSenderAccount>,
}

#[derive(Debug, serde::Serialize)]
pub struct CampaignSenderChange {
    pub account_id: String,
    pub email: String,
    pub campaign_sender: bool,
    /// Active campaigns paused because their sender was switched off.
    pub paused_campaigns: usize,
}

pub fn settings(db_path: &str) -> Result<CampaignSettings, AppError> {
    let conn = open_db(db_path)?;
    let accounts = db::accounts::list(&conn)?
        .into_iter()
        .map(|a| CampaignSenderAccount {
            id: a.id,
            email: a.email,
            display_name: a.display_name,
            campaign_sender: a.campaign_sender,
        })
        .collect();
    Ok(CampaignSettings {
        postal_address: db::campaigns::get_postal_address(&conn)?,
        accounts,
    })
}

pub fn set_sender(
    db_path: &str,
    account_id: &str,
    enabled: bool,
) -> Result<CampaignSenderChange, AppError> {
    let conn = open_db(db_path)?;
    let account = db::accounts::get_by_id(&conn, account_id)?
        .ok_or_else(|| AppError::General(format!("account '{account_id}' not found")))?;
    db::accounts::set_campaign_sender(&conn, account_id, enabled)?;
    let paused = if enabled {
        0
    } else {
        db::campaigns::pause_campaigns_for_disabled_sender(&conn, account_id, "remote")?
    };
    if enabled {
        post_macos_notification(
            "CXMail Campaign Sender Enabled (Remote)",
            &format!("{} can now send approved campaigns", account.email),
        );
    }
    Ok(CampaignSenderChange {
        account_id: account.id,
        email: account.email,
        campaign_sender: enabled,
        paused_campaigns: paused,
    })
}

pub fn set_postal_address(db_path: &str, address: &str) -> Result<Option<String>, AppError> {
    let conn = open_db(db_path)?;
    db::campaigns::set_postal_address(&conn, address)?;
    db::campaigns::get_postal_address(&conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDb(std::path::PathBuf);
    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_db() -> (TempDb, String) {
        let dir = std::env::temp_dir().join(format!(
            "cxmail-remote-campaigns-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cxmail.db");
        let conn = Connection::open(&path).unwrap();
        db::schema::initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts (id, email, display_name, provider, imap_host, smtp_host)
             VALUES ('acct-1', 'me@example.com', 'Me', 'gmail', 'imap.example.com', 'smtp.example.com')",
            [],
        )
        .unwrap();
        (TempDb(dir), path.to_string_lossy().into_owned())
    }

    #[test]
    fn remote_settings_toggle_sender_and_postal_address() {
        std::env::set_var("CXMAIL_DISABLE_NOTIFICATIONS", "1");
        let (_dir, path) = temp_db();
        let s = settings(&path).unwrap();
        assert_eq!(s.postal_address, None);
        assert_eq!(s.accounts.len(), 1);
        assert!(!s.accounts[0].campaign_sender, "senders start off");

        let on = set_sender(&path, "acct-1", true).unwrap();
        assert!(on.campaign_sender);
        assert!(settings(&path).unwrap().accounts[0].campaign_sender);

        let off = set_sender(&path, "acct-1", false).unwrap();
        assert!(!off.campaign_sender);
        assert_eq!(off.paused_campaigns, 0);

        assert!(set_sender(&path, "missing", true).is_err());

        let saved = set_postal_address(&path, "  1 Main St\nSpringfield  ").unwrap();
        assert_eq!(saved.as_deref(), Some("1 Main St\nSpringfield"));
        assert!(set_postal_address(&path, &"x".repeat(501)).is_err());
    }
}
