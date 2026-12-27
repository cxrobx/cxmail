//! Human-only campaign review & control helpers for CXMail Remote.
//!
//! Deliberately NOT MCP tools: `cxmail-mcp remote campaign-*` is invoked by the
//! authenticated Remote web server (`remote/server.py`) over the signed helper
//! binary, and every approval/resume requires the exact `(steps_sha256,
//! list_sha256)` pair shown on screen — the same digest-binding contract as
//! `remote_send.rs`.

use crate::db;
mod stage;
pub use stage::{
    allow_held, approve_proposal, discard_edit, emails_to_check, find_email, leave_out, open_email, preview_proposal,
    save_email, stage_proposal, suggest_edit, valid_id, wording_waiting,
    WAITING_WORDING,
};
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
    let mut conn = Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let tx = conn.transaction()?;
    let mut preview = db::campaigns::preview_campaign(&tx, campaign_id, sample_count, None)?;
    if tx.query_row("SELECT EXISTS(SELECT 1 FROM campaign_experiments WHERE campaign_id=?1)",
                    [campaign_id], |r| r.get::<_, bool>(0))? {
        preview.review_sha256 = Some(db::campaigns::studio::review_version(&tx, campaign_id)?);
    }
    hold_unapplied_wording(&tx, &mut preview)?;
    Ok(preview)
}

/// Campaigns made on a Mac that shows another Mac's campaigns would never appear
/// on any screen. A file that can't be read refuses too: see `campaign_host.rs`.
pub fn refuse_if_elsewhere(db_path: &str) -> Result<(), AppError> {
    let file = std::path::Path::new(db_path).with_file_name("campaign-host.json");
    if file.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(());
    }
    let here = std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .is_some_and(|v| v["this_mac"] == true);
    if here {
        return Ok(());
    }
    Err(AppError::General(
        "Campaigns run on another Mac (campaign-host.json). Create this campaign with CXMail’s tools there.".into(),
    ))
}

/// Block ordinary approval while a draft has a prepared plan nobody applied.
pub fn hold_unapplied_wording(
    conn: &Connection,
    preview: &mut CampaignPreview,
) -> Result<(), AppError> {
    if wording_waiting(conn, &preview.campaign_id)? {
        preview.blockers.push(WAITING_WORDING.into());
    }
    Ok(())
}

/// The same rule at the point of approval: a screen loaded before the plan was
/// prepared, or an older client, must not get past it.
pub fn refuse_unapplied_wording(conn: &Connection, campaign_id: &str) -> Result<(), AppError> {
    if wording_waiting(conn, campaign_id)? {
        return Err(AppError::General(format!("Cannot approve yet. {WAITING_WORDING}")));
    }
    Ok(())
}

pub fn approve(
    db_path: &str,
    campaign_id: &str,
    steps_sha256: &str,
    list_sha256: &str,
    version: Option<&str>,
) -> Result<CampaignApproval, AppError> {
    let mut conn = open_db(db_path)?;
    refuse_unapplied_wording(&conn, campaign_id)?;
    let approval = db::campaigns::approve_reviewed_campaign(
        &mut conn,
        campaign_id,
        steps_sha256,
        list_sha256,
        "remote",
        version,
    )?;
    notify_approval(&conn, campaign_id);
    Ok(approval)
}

fn notify_approval(conn: &Connection, campaign_id: &str) {
    let summary = db::campaigns::get_campaign_summary(conn, campaign_id)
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
}

/// Send one held email anyway (`campaign-approve --email`, human-only like the
/// rest of `campaign-approve`, and denied to agent shells by the same rule).
pub fn allow_email(
    db_path: &str,
    campaign_id: &str,
    recipient_id: i64,
    content_sha256: &str,
) -> Result<CampaignDetail, AppError> {
    let mut conn = open_db(db_path)?;
    allow_held(&mut conn, campaign_id, recipient_id, content_sha256, "remote")
}

/// `campaign-email <campaign> <recipient id>`: one person's email, ready to edit.
pub fn email_editor(
    db_path: &str,
    campaign_id: &str,
    recipient_id: i64,
) -> Result<db::campaigns::edits::Editor, AppError> {
    let mut conn = Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let tx = conn.transaction()?;
    open_email(&tx, campaign_id, recipient_id)
}

/// `campaign-approve --edit`, JSON on stdin: save one person's email. On an
/// approved campaign that approves the new words, so it is a flag of
/// `campaign-approve` and the agent-shell rule already denies it.
pub fn edit_email(
    db_path: &str,
    input: impl std::io::Read,
) -> Result<db::campaigns::edits::Editor, AppError> {
    let input: db::campaigns::edits::Save = serde_json::from_reader(input.take(200_000))
        .map_err(|_| AppError::General("Invalid campaign email".into()))?;
    save_email(&mut open_db(db_path)?, &input, "remote")
}

/// Which email, as it was on screen.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OneEmail {
    campaign_id: String,
    recipient_id: i64,
    revision: String,
}

impl OneEmail {
    fn read(input: impl std::io::Read) -> Result<Self, AppError> {
        serde_json::from_reader(input.take(4096))
            .map_err(|_| AppError::General("Invalid campaign email".into()))
    }
}

/// `campaign-approve --leave-out`, JSON on stdin: this person gets nothing from
/// the campaign. A flag of `campaign-approve`, so agent shells are already denied it.
pub fn leave_out_email(
    db_path: &str,
    input: impl std::io::Read,
) -> Result<db::campaigns::edits::Editor, AppError> {
    let i = OneEmail::read(input)?;
    leave_out(&mut open_db(db_path)?, &i.campaign_id, i.recipient_id, &i.revision, "remote")
}

/// `campaign-approve --discard-edit`, JSON on stdin: drop a suggested edit, so
/// the approved words go back in line to send. Human-only for that reason.
pub fn discard_email_edit(
    db_path: &str,
    input: impl std::io::Read,
) -> Result<db::campaigns::edits::Editor, AppError> {
    let i = OneEmail::read(input)?;
    discard_edit(&mut open_db(db_path)?, &i.campaign_id, i.recipient_id, &i.revision, "remote")
}

/// `campaign-check-record`: verdicts from the owner's own check, JSON on stdin.
/// An agent may run this. It can clear or hold an email, never approve or send.
pub fn record_checks(db_path: &str, input: impl std::io::Read) -> Result<usize, AppError> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Input {
        campaign_id: String,
        verdicts: Vec<db::campaigns::email_check::Verdict>,
    }
    let input: Input = serde_json::from_reader(input.take(16_000_000))
        .map_err(|_| AppError::General("Invalid email check result".into()))?;
    let mut conn = open_db(db_path)?;
    db::campaigns::email_check::record(&mut conn, &input.campaign_id, &input.verdicts)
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

/// Delete a never-sent campaign from Remote. Safe direction (it removes mail
/// that would have gone out), so the agent-shell hook does not deny it; the
/// database refuses any campaign with a send row or one that is sending.
pub fn delete(db_path: &str, campaign_id: &str) -> Result<CampaignSummary, AppError> {
    let conn = open_db(db_path)?;
    db::campaigns::delete_campaign(&conn, campaign_id, "remote")
}

/// Set, move or clear a campaign's start date from Remote. Remote is a person,
/// so it may bring the date earlier or clear it (agents may only push it
/// later; see `db::campaigns::set_campaign_start_date`). The agent-shell hook
/// denies this subcommand for that reason.
pub fn set_start_date(
    db_path: &str,
    campaign_id: &str,
    start_date: Option<&str>,
) -> Result<CampaignDetail, AppError> {
    let mut conn = open_db(db_path)?;
    db::campaigns::set_campaign_start_date(&mut conn, campaign_id, start_date, "remote")
}

/// Print or hide the postal address line in one campaign's emails.
/// `campaign-postal-address <id> show|hide`: a form of that subcommand, so the
/// agent-shell rule already denies it.
pub fn set_show_postal_address(
    db_path: &str,
    campaign_id: &str,
    show: bool,
) -> Result<CampaignDetail, AppError> {
    let mut conn = open_db(db_path)?;
    db::campaigns::set_campaign_show_postal_address(&mut conn, campaign_id, show, "remote")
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
) -> Result<db::accounts::CampaignSenderChange, AppError> {
    let conn = open_db(db_path)?;
    let change = db::accounts::set_campaign_sender(
        &conn,
        db::accounts::CampaignSenderAccount::Id(account_id),
        enabled,
        db::accounts::CampaignSenderActor::Remote,
    )?;
    if enabled {
        post_macos_notification(
            "CXMail Campaign Sender Enabled (Remote)",
            &format!("{} can now send approved campaigns", change.email),
        );
    }
    Ok(change)
}

pub fn set_postal_address(db_path: &str, address: &str) -> Result<Option<String>, AppError> {
    let conn = open_db(db_path)?;
    db::campaigns::set_postal_address(&conn, address)?;
    db::campaigns::get_postal_address(&conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) struct TempDb(pub(super) std::path::PathBuf);
    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn temp_db() -> (TempDb, String) {
        // Parallel tests can start within the same clock tick on macOS.
        let dir = std::env::temp_dir().join(format!("cxmail-remote-campaigns-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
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

    #[test]
    fn campaigns_are_not_created_where_no_screen_would_show_them() {
        let (dir, path) = temp_db();
        let file = dir.0.join("campaign-host.json");
        assert!(refuse_if_elsewhere(&path).is_ok(), "no setting: campaigns live here");
        std::fs::write(&file, r#"{"base_url":"https://studio.example","this_mac":true}"#).unwrap();
        assert!(refuse_if_elsewhere(&path).is_ok());
        for other in [r#"{"base_url":"https://studio.example","this_mac":false}"#, "", "{}"] {
            std::fs::write(&file, other).unwrap();
            assert!(refuse_if_elsewhere(&path).is_err(), "{other}");
        }
    }

    #[test]
    fn remote_delete_removes_a_never_sent_campaign_and_refuses_a_sent_one() {
        std::env::set_var("CXMAIL_DISABLE_NOTIFICATIONS", "1");
        let (_dir, path) = temp_db();
        set_sender(&path, "acct-1", true).unwrap();
        let conn = open_db(&path).unwrap();
        let input = |name: &str| db::campaigns::CreateCampaignInput {
            name: name.into(),
            account_id: "acct-1".into(),
            slots: vec![],
            steps: vec![db::campaigns::StepInput {
                step_order: 1,
                subject_template: Some("Hello".into()),
                body_template: "Hi there.".into(),
                delay_days: 0,
                delay_seconds_override: None,
            }],
            daily_cap: None,
            min_gap_seconds: None,
            max_gap_seconds: None,
            window_days: None,
            window_start_hour: None,
            window_end_hour: None,
            approval_ttl_days: None,
            start_date: None,
        };
        let draft = db::campaigns::create_campaign(&conn, input("Draft"), "mcp").unwrap();
        let sent = db::campaigns::create_campaign(&conn, input("Sent"), "mcp").unwrap();
        db::campaigns::add_recipients(
            &conn,
            &sent.summary.id,
            &[db::campaigns::RecipientInput { email: "a@harbor.example".into(), slots: Default::default() }],
            "mcp",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO campaign_sends (campaign_id, recipient_id, step_order, account_id, status)
             SELECT campaign_id, id, 1, 'acct-1', 'sent' FROM campaign_recipients WHERE campaign_id = ?1",
            [&sent.summary.id],
        )
        .unwrap();
        drop(conn);

        assert_eq!(delete(&path, &draft.summary.id).unwrap().name, "Draft");
        assert!(detail(&path, &draft.summary.id).is_err());
        let err = delete(&path, &sent.summary.id).unwrap_err().to_string();
        assert!(err.contains("already sent 1 email;"), "{err}");
        assert!(delete(&path, "missing").unwrap_err().to_string().contains("not found"));
    }
}
