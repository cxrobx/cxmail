//! SQLite persistence and transactional state machine for CXMail Campaigns.
//!
//! Enforces the core invariants at the database layer:
//! - Only accounts with `campaign_sender = 1` may own or send campaigns.
//! - Approval requires a configured CAN-SPAM postal address and binds both
//!   `steps_sha256`, `list_sha256` and `terms_sha256` inside an immediate write transaction.
//! - Editing steps/slots/limits or adding recipients after approval pauses the
//!   campaign with `needs_reapproval = 1`.
//! - Claim-before-send transitions `pending -> sending` in one `BEGIN IMMEDIATE`
//!   transaction before SMTP is ever touched; stale `sending` rows transition to
//!   `unknown` and are never retried.
//! - Daily caps and jittered gaps are enforced across *all* campaigns sharing a
//!   sender account.

pub mod edits;
pub mod email_check;
pub mod studio;
pub mod reply_context;
use crate::db::{accounts, identities};
use crate::error::AppError;
use chrono::{DateTime, Duration, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use cxmail_core::campaigns::{
    check_recipient_slots, compose_campaign_html_body, compose_campaign_plain_body,
    compute_list_sha256, compute_steps_sha256, evaluate_rate_thresholds, extract_domain,
    is_valid_email, is_within_sending_window, jittered_gap_seconds, list_unsubscribe_header,
    next_window_open, normalize_email, normalize_suppression_pattern, parse_window_days,
    render_step_subject, render_template, validate_declared_slots, validate_limits,
    validate_steps_against_slots, CanonicalRecipient, CanonicalStep, SuppressionKind,
    DEFAULT_APPROVAL_TTL_DAYS, DEFAULT_DAILY_CAP, DEFAULT_MAX_GAP_SECONDS,
    DEFAULT_MIN_GAP_SECONDS, DEFAULT_WINDOW_DAYS, DEFAULT_WINDOW_END_HOUR,
    DEFAULT_WINDOW_START_HOUR, MAX_DAILY_CAP,
};
use cxmail_core::campaigns::{parse_start_date, start_date_reached, validate_new_start_date};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub const SETTING_POSTAL_ADDRESS: &str = "postal_address";
pub const SETTING_DAILY_DIGEST_LAST_DATE: &str = "daily_digest_last_date";

/// Create all campaign tables and indexes idempotently (schema v67).
pub fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS campaign_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        );

        CREATE TABLE IF NOT EXISTS suppressions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            pattern TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL CHECK (kind IN ('address', 'domain')),
            source TEXT NOT NULL CHECK (source IN ('unsubscribe', 'bounce', 'manual', 'agent')),
            reason TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE INDEX IF NOT EXISTS idx_suppressions_kind_pattern ON suppressions(kind, pattern);

        CREATE TABLE IF NOT EXISTS campaigns (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            account_id TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'draft'
                CHECK (status IN ('draft', 'approved', 'sending', 'paused', 'completed', 'stopped')),
            slots_json TEXT NOT NULL DEFAULT '[]',
            daily_cap INTEGER NOT NULL DEFAULT 30,
            min_gap_seconds INTEGER NOT NULL DEFAULT 90,
            max_gap_seconds INTEGER NOT NULL DEFAULT 180,
            window_days TEXT NOT NULL DEFAULT '1,2,3,4,5',
            window_start_hour INTEGER NOT NULL DEFAULT 8,
            window_end_hour INTEGER NOT NULL DEFAULT 18,
            approval_ttl_days INTEGER NOT NULL DEFAULT 14,
            needs_reapproval INTEGER NOT NULL DEFAULT 0,
            reapproval_kind TEXT,
            pause_reason TEXT,
            created_by TEXT NOT NULL DEFAULT 'agent',
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (account_id) REFERENCES accounts(id) ON DELETE RESTRICT
        );
        CREATE INDEX IF NOT EXISTS idx_campaigns_status ON campaigns(status);
        CREATE INDEX IF NOT EXISTS idx_campaigns_account ON campaigns(account_id);

        CREATE TABLE IF NOT EXISTS campaign_steps (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            campaign_id TEXT NOT NULL,
            step_order INTEGER NOT NULL,
            subject_template TEXT,
            body_template TEXT NOT NULL,
            delay_days INTEGER NOT NULL DEFAULT 0,
            delay_seconds_override INTEGER,
            UNIQUE(campaign_id, step_order),
            FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS campaign_recipients (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            campaign_id TEXT NOT NULL,
            email TEXT NOT NULL,
            slots_json TEXT NOT NULL DEFAULT '{}',
            status TEXT NOT NULL DEFAULT 'pending'
                CHECK (status IN ('pending', 'active', 'replied', 'bounced', 'unsubscribed', 'excluded', 'done')),
            exclude_reason TEXT,
            approved_at TEXT,
            reply_account_id TEXT,
            reply_folder_name TEXT,
            reply_message_uid INTEGER,
            reply_thread_root_id TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_campaign_recipients_unique_non_dup
            ON campaign_recipients(campaign_id, email)
            WHERE exclude_reason IS NULL OR exclude_reason != 'duplicate';
        CREATE INDEX IF NOT EXISTS idx_campaign_recipients_campaign_status
            ON campaign_recipients(campaign_id, status);
        CREATE INDEX IF NOT EXISTS idx_campaign_recipients_email
            ON campaign_recipients(email);

        CREATE TABLE IF NOT EXISTS campaign_sends (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            campaign_id TEXT NOT NULL,
            recipient_id INTEGER NOT NULL,
            step_order INTEGER NOT NULL,
            account_id TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending'
                CHECK (status IN ('pending', 'sending', 'sent', 'failed', 'unknown')),
            rendered_subject TEXT,
            message_id TEXT,
            error_message TEXT,
            claimed_at TEXT,
            sent_at TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            UNIQUE(campaign_id, recipient_id, step_order),
            FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE,
            FOREIGN KEY (recipient_id) REFERENCES campaign_recipients(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_campaign_sends_account_sent
            ON campaign_sends(account_id, status, sent_at);
        CREATE INDEX IF NOT EXISTS idx_campaign_sends_message_id
            ON campaign_sends(message_id);
        CREATE INDEX IF NOT EXISTS idx_campaign_sends_campaign_status
            ON campaign_sends(campaign_id, status);

        CREATE TABLE IF NOT EXISTS campaign_approvals (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            campaign_id TEXT NOT NULL,
            steps_sha256 TEXT NOT NULL,
            list_sha256 TEXT NOT NULL,
            account_id TEXT NOT NULL,
            daily_cap INTEGER NOT NULL,
            min_gap_seconds INTEGER NOT NULL,
            max_gap_seconds INTEGER NOT NULL,
            window_days TEXT NOT NULL,
            window_start_hour INTEGER NOT NULL,
            window_end_hour INTEGER NOT NULL,
            expires_at TEXT NOT NULL,
            approver_surface TEXT NOT NULL CHECK (approver_surface IN ('desktop', 'remote')),
            approval_kind TEXT NOT NULL DEFAULT 'full' CHECK (approval_kind IN ('full', 'delta', 'resume')),
            recipient_count INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_campaign_approvals_campaign
            ON campaign_approvals(campaign_id, id DESC);

        CREATE TABLE IF NOT EXISTS campaign_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            campaign_id TEXT NOT NULL,
            event_type TEXT NOT NULL,
            actor TEXT NOT NULL,
            detail_json TEXT NOT NULL DEFAULT '{}',
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_campaign_events_campaign
            ON campaign_events(campaign_id, id DESC);
        "#,
    )
}

// ─── Data types ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Suppression {
    pub id: i64,
    pub pattern: String,
    pub kind: String,
    pub source: String,
    pub reason: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuppressionMatch {
    Address(String),
    Domain(String),
}

impl SuppressionMatch {
    pub fn exclude_reason(&self) -> &'static str {
        match self {
            Self::Address(_) => "suppressed_address",
            Self::Domain(_) => "suppressed_domain",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignStep {
    pub id: i64,
    pub campaign_id: String,
    pub step_order: i32,
    pub subject_template: Option<String>,
    pub body_template: String,
    pub delay_days: i32,
    pub delay_seconds_override: Option<i64>,
}

impl CampaignStep {
    pub fn to_canonical(&self) -> CanonicalStep {
        CanonicalStep {
            step_order: self.step_order,
            subject_template: self.subject_template.clone(),
            body_template: self.body_template.clone(),
            delay_days: self.delay_days,
            delay_seconds_override: self.delay_seconds_override,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignRecipient {
    pub id: i64,
    pub campaign_id: String,
    pub email: String,
    pub slots: BTreeMap<String, String>,
    pub status: String,
    pub exclude_reason: Option<String>,
    pub approved_at: Option<String>,
    pub steps_sent: i32,
    pub last_sent_at: Option<String>,
    pub reply_account_id: Option<String>,
    pub reply_folder_name: Option<String>,
    pub reply_message_uid: Option<u32>,
    pub reply_thread_root_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignApproval {
    pub id: i64,
    pub campaign_id: String,
    pub steps_sha256: String,
    pub list_sha256: String,
    pub account_id: String,
    pub daily_cap: i32,
    pub min_gap_seconds: i32,
    pub max_gap_seconds: i32,
    pub window_days: String,
    pub window_start_hour: i32,
    pub window_end_hour: i32,
    pub expires_at: String,
    pub approver_surface: String,
    pub approval_kind: String,
    pub recipient_count: i32,
    pub created_at: String,
    /// The start date the person saw when approving (NULL = as soon as approved).
    #[serde(default)]
    pub start_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignEvent {
    pub id: i64,
    pub campaign_id: String,
    pub event_type: String,
    pub actor: String,
    pub detail: serde_json::Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignCounts {
    pub total_recipients: i32,
    pub eligible: i32,
    pub pending: i32,
    pub active: i32,
    pub done: i32,
    pub replied: i32,
    pub bounced: i32,
    pub unsubscribed: i32,
    pub excluded: i32,
    pub sends_sent: i32,
    pub sends_unknown: i32,
    pub sends_failed: i32,
    pub sends_today_campaign: i32,
    pub sends_today_account: i32,
    pub delta_new_recipients: i32,
    /// Every `campaign_sends` row in any status (pending, sending, sent,
    /// failed, unknown). Zero means nothing was ever handed to SMTP, which is
    /// the condition for deleting a campaign and for "Stopped · never sent".
    #[serde(default)]
    pub sends_total: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignSummary {
    pub id: String,
    pub name: String,
    pub account_id: String,
    pub sender_email: String,
    pub sender_is_campaign_account: bool,
    pub status: String,
    pub slots: Vec<String>,
    pub daily_cap: i32,
    pub min_gap_seconds: i32,
    pub max_gap_seconds: i32,
    pub window_days: String,
    pub window_start_hour: i32,
    pub window_end_hour: i32,
    pub approval_ttl_days: i32,
    pub needs_reapproval: bool,
    pub reapproval_kind: Option<String>,
    pub pause_reason: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub step_count: i32,
    pub counts: CampaignCounts,
    pub next_send_at: Option<String>,
    pub latest_approval: Option<CampaignApproval>,
    /// Local calendar day (`YYYY-MM-DD`) sending may begin; None = as soon as approved.
    #[serde(default)]
    pub start_date: Option<String>,
    /// Approved (or sending) but waiting for a start date that hasn't arrived.
    /// A label on top of the status, not a status of its own.
    #[serde(default)]
    pub scheduled: bool,
    /// Whether this campaign's emails print the postal address under the
    /// unsubscribe line. Only a person can hide it.
    #[serde(default = "shown")]
    pub show_postal_address: bool,
    /// Suggested edits to single emails, waiting for a person. Those emails wait too.
    #[serde(default)]
    pub edits_waiting: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignDetail {
    #[serde(default)]
    pub performance: studio::Performance,
    /// Absent on an install that doesn't use the email check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_check: Option<email_check::Summary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<edits::Waiting>,
    /// First subject per recipient, for a campaign whose plan wrote each email.
    /// Anywhere else the step's own subject and the recipient's slots give it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub subjects: BTreeMap<i64, String>,
    pub summary: CampaignSummary,
    pub steps: Vec<CampaignStep>,
    pub recipients: Vec<CampaignRecipient>,
    pub events: Vec<CampaignEvent>,
    pub steps_sha256: String,
    pub list_sha256: String,
    /// See `terms_sha256()`.
    #[serde(default)]
    pub terms_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignSidebarSummary {
    pub needs_approval: i32,
    pub paused_stop_rule: i32,
    pub sending: i32,
    pub total: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignFingerprints {
    pub steps_sha256: String,
    pub list_sha256: String,
    pub eligible_count: i32,
    pub delta_new_count: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepInput {
    pub step_order: i32,
    pub subject_template: Option<String>,
    pub body_template: String,
    pub delay_days: i32,
    pub delay_seconds_override: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateCampaignInput {
    pub name: String,
    pub account_id: String,
    pub slots: Vec<String>,
    pub steps: Vec<StepInput>,
    pub daily_cap: Option<i32>,
    pub min_gap_seconds: Option<i32>,
    pub max_gap_seconds: Option<i32>,
    pub window_days: Option<String>,
    pub window_start_hour: Option<i32>,
    pub window_end_hour: Option<i32>,
    pub approval_ttl_days: Option<i32>,
    /// Optional planned start (`YYYY-MM-DD`, local). Nothing sends before it.
    #[serde(default)]
    pub start_date: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateCampaignInput {
    pub name: Option<String>,
    pub slots: Option<Vec<String>>,
    pub steps: Option<Vec<StepInput>>,
    pub daily_cap: Option<i32>,
    pub min_gap_seconds: Option<i32>,
    pub max_gap_seconds: Option<i32>,
    pub window_days: Option<String>,
    pub window_start_hour: Option<i32>,
    pub window_end_hour: Option<i32>,
    pub approval_ttl_days: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipientInput {
    pub email: String,
    #[serde(default)]
    pub slots: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExcludedRecipientReport {
    pub email: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddRecipientsResult {
    pub added: usize,
    pub excluded: Vec<ExcludedRecipientReport>,
    pub triggered_reapproval: bool,
    pub list_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderedSampleStep {
    pub step_order: i32,
    pub delay_days: i32,
    pub subject: String,
    pub body_plain: String,
    pub body_html: Option<String>,
    pub list_unsubscribe: String,
    pub threaded_reply: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderedSample {
    pub label: String,
    pub email: String,
    pub slots: BTreeMap<String, String>,
    pub is_delta_new: bool,
    pub steps: Vec<RenderedSampleStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExclusionGroup {
    pub reason: String,
    pub count: usize,
    pub emails: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampaignPreview {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_sha256: Option<String>,
    #[serde(default)]
    pub forecast: studio::Forecast,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_check: Option<email_check::Summary>,
    pub campaign_id: String,
    pub campaign_name: String,
    pub status: String,
    pub sender_account_id: String,
    pub sender_email: String,
    pub sender_display_name: Option<String>,
    pub sender_is_campaign_account: bool,
    pub postal_address: Option<String>,
    #[serde(default = "shown")]
    pub show_postal_address: bool,
    pub steps: Vec<CampaignStep>,
    pub samples: Vec<RenderedSample>,
    pub eligible_count: i32,
    pub delta_new_count: i32,
    pub previously_approved_count: i32,
    pub excluded_total: usize,
    pub exclusions: Vec<ExclusionGroup>,
    pub daily_cap: i32,
    pub sends_today_account: i32,
    pub min_gap_seconds: i32,
    pub max_gap_seconds: i32,
    pub window_days: String,
    pub window_start_hour: i32,
    pub window_end_hour: i32,
    pub approval_ttl_days: i32,
    pub estimated_expiry: String,
    #[serde(default)]
    pub start_date: Option<String>,
    pub steps_sha256: String,
    pub list_sha256: String,
    /// See `terms_sha256()`.
    #[serde(default)]
    pub terms_sha256: String,
    pub needs_reapproval: bool,
    pub reapproval_kind: Option<String>,
    pub blockers: Vec<String>,
}

/// A claimed send ready to be transmitted over SMTP.
#[derive(Debug, Clone)]
pub struct ClaimedSend {
    pub send_id: i64,
    pub campaign_id: String,
    pub campaign_name: String,
    pub recipient_id: i64,
    pub recipient_email: String,
    pub recipient_slots: BTreeMap<String, String>,
    pub account_id: String,
    pub sender_email: String,
    pub sender_display_name: Option<String>,
    pub sender_signature: Option<String>,
    pub postal_address: String,
    pub step_order: i32,
    pub total_steps: i32,
    pub rendered_subject: String,
    pub rendered_body_plain: String,
    pub rendered_body_html: Option<String>,
    pub list_unsubscribe: String,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum SendOutcome {
    Sent {
        message_id: String,
        rendered_subject: String,
    },
    FailedPreSend(String),
    Unknown(String),
}

#[derive(Debug, Clone)]
pub struct ClaimTickNotice {
    pub campaign_id: String,
    pub campaign_name: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct StaleSend {
    pub send_id: i64,
    pub campaign_id: String,
    pub recipient_email: String,
    pub step_order: i32,
}

// ─── Settings ─────────────────────────────────────────────────────────────────

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>, AppError> {
    conn.query_row(
        "SELECT value FROM campaign_settings WHERE key = ?1",
        params![key],
        |r| r.get(0),
    )
    .optional()
    .map_err(AppError::Database)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO campaign_settings (key, value, updated_at)
         VALUES (?1, ?2, datetime('now'))
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = datetime('now')",
        params![key, value],
    )?;
    Ok(())
}

const SETTING_PROTECTED_SENDER_DOMAINS: &str = "protected_sender_domains";

pub(super) fn migrate_sender_policy(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS campaign_sender_audit (
            id INTEGER PRIMARY KEY,
            account_id TEXT NOT NULL,
            email TEXT NOT NULL,
            actor TEXT NOT NULL CHECK (actor IN ('mcp', 'desktop', 'remote')),
            old_enabled INTEGER NOT NULL,
            new_enabled INTEGER NOT NULL,
            changed_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        );",
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO campaign_settings (key, value, updated_at)
         VALUES (?1, ?2, datetime('now'))",
        params![
            SETTING_PROTECTED_SENDER_DOMAINS,
            "cxventures.io\nartistadvisory.io\npocketbuddy.org\nchrisx.art\nteacherhero.org"
        ],
    )?;
    Ok(())
}

pub fn protected_sender_domains(conn: &Connection) -> Result<String, AppError> {
    get_setting(conn, SETTING_PROTECTED_SENDER_DOMAINS)?.ok_or_else(|| {
        AppError::General("Protected campaign sender domains setting is missing".into())
    })
}

pub(super) fn normalize_sender_domain(domain: &str) -> Option<String> {
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    (domain.len() <= 253
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }))
    .then_some(domain)
}

pub fn set_protected_sender_domains(conn: &Connection, domains: &str) -> Result<String, AppError> {
    if domains.len() > 16_384 {
        return Err(AppError::General(
            "Protected domain list exceeds 16 KiB".into(),
        ));
    }
    let mut normalized = BTreeSet::new();
    for domain in domains
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        normalized.insert(normalize_sender_domain(domain).ok_or_else(|| {
            AppError::General(format!(
                "Invalid domain '{domain}'. Enter one DNS domain per line."
            ))
        })?);
    }
    let value = normalized.into_iter().collect::<Vec<_>>().join("\n");
    set_setting(conn, SETTING_PROTECTED_SENDER_DOMAINS, &value)?;
    Ok(value)
}

pub fn get_postal_address(conn: &Connection) -> Result<Option<String>, AppError> {
    Ok(get_setting(conn, SETTING_POSTAL_ADDRESS)?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty()))
}

pub fn set_postal_address(conn: &Connection, address: &str) -> Result<(), AppError> {
    let trimmed = address.trim();
    if trimmed.len() > 500 {
        return Err(AppError::General(
            "postal address must be 500 characters or fewer".into(),
        ));
    }
    set_setting(conn, SETTING_POSTAL_ADDRESS, trimmed)
}

/// v83: `campaigns.show_postal_address` (`specs/campaigns.md` § Postal address
/// line). On for every existing and new campaign.
pub(crate) fn migrate_show_postal_address(conn: &Connection) -> rusqlite::Result<()> {
    let present: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('campaigns') WHERE name = 'show_postal_address')",
        [],
        |r| r.get(0),
    )?;
    if !present {
        conn.execute_batch(
            "ALTER TABLE campaigns ADD COLUMN show_postal_address INTEGER NOT NULL DEFAULT 1;",
        )?;
    }
    Ok(())
}

/// Older peers don't send the field, and they always print the address.
fn shown() -> bool {
    true
}

fn shows_postal_address(conn: &Connection, campaign_id: &str) -> Result<bool, AppError> {
    Ok(conn.query_row(
        "SELECT show_postal_address FROM campaigns WHERE id = ?1",
        [campaign_id],
        |r| r.get(0),
    )?)
}

/// Print or hide the postal address line in one campaign's emails, from its next
/// send on. People only: the address is there because the law asks for it. The
/// saved address stays, and without one nothing can be approved or sent.
///
/// The footer is outside both approval fingerprints and the email check, so
/// neither is undone. `updated_at` stays too: moving it would make wording
/// prepared for this campaign look out of date.
pub fn set_campaign_show_postal_address(
    conn: &mut Connection,
    campaign_id: &str,
    show: bool,
    actor: &str,
) -> Result<CampaignDetail, AppError> {
    if !matches!(actor, "desktop" | "remote") {
        return Err(AppError::General(
            "only a person can show or hide the mailing address, in CXMail Desktop or Remote".into(),
        ));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let row: Option<(String, bool)> = tx
        .query_row(
            "SELECT status, show_postal_address FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (status, current) =
        row.ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;
    if matches!(status.as_str(), "stopped" | "completed") {
        return Err(AppError::General(format!(
            "cannot change the mailing address of a {status} campaign"
        )));
    }
    if current != show {
        tx.execute(
            "UPDATE campaigns SET show_postal_address = ?2 WHERE id = ?1",
            params![campaign_id, show],
        )?;
        let event = if show { "mailing_address_shown" } else { "mailing_address_hidden" };
        log_event(&tx, campaign_id, event, actor, &serde_json::json!({}))?;
    }
    tx.commit()?;
    get_campaign_detail(conn, campaign_id)?
        .ok_or_else(|| AppError::General("campaign disappeared".into()))
}

// ─── Suppressions ─────────────────────────────────────────────────────────────

pub fn list_suppressions(
    conn: &Connection,
    query: Option<&str>,
) -> Result<Vec<Suppression>, AppError> {
    let q = query
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let mut rows_out = Vec::new();
    if let Some(needle) = q {
        let like = format!("%{needle}%");
        let mut stmt = conn.prepare(
            "SELECT id, pattern, kind, source, reason, created_at
             FROM suppressions
             WHERE pattern LIKE ?1 OR COALESCE(reason, '') LIKE ?1
             ORDER BY id DESC",
        )?;
        let rows = stmt.query_map(params![like], map_suppression)?;
        for r in rows {
            rows_out.push(r?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, pattern, kind, source, reason, created_at
             FROM suppressions
             ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], map_suppression)?;
        for r in rows {
            rows_out.push(r?);
        }
    }
    Ok(rows_out)
}

fn map_suppression(row: &rusqlite::Row<'_>) -> rusqlite::Result<Suppression> {
    Ok(Suppression {
        id: row.get(0)?,
        pattern: row.get(1)?,
        kind: row.get(2)?,
        source: row.get(3)?,
        reason: row.get(4)?,
        created_at: row.get(5)?,
    })
}

pub fn add_suppression(
    conn: &Connection,
    target: &str,
    source: &str,
    reason: Option<&str>,
) -> Result<Suppression, AppError> {
    if !matches!(source, "unsubscribe" | "bounce" | "manual" | "agent") {
        return Err(AppError::General(format!(
            "invalid suppression source: {source}"
        )));
    }
    let (pattern, kind) =
        normalize_suppression_pattern(target).map_err(AppError::General)?;
    let kind_str = match kind {
        SuppressionKind::Address => "address",
        SuppressionKind::Domain => "domain",
    };
    let clean_reason = reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(240).collect::<String>());
    conn.execute(
        "INSERT INTO suppressions (pattern, kind, source, reason)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(pattern) DO NOTHING",
        params![pattern, kind_str, source, clean_reason],
    )?;
    conn.query_row(
        "SELECT id, pattern, kind, source, reason, created_at FROM suppressions WHERE pattern = ?1",
        params![pattern],
        map_suppression,
    )
    .map_err(AppError::Database)
}

/// Remove a suppression entry by id. HUMAN-ONLY (desktop Settings IPC; never MCP).
pub fn remove_suppression(conn: &Connection, id: i64) -> Result<bool, AppError> {
    let changed = conn.execute("DELETE FROM suppressions WHERE id = ?1", params![id])?;
    Ok(changed > 0)
}

pub fn check_suppressed(
    conn: &Connection,
    email: &str,
) -> Result<Option<SuppressionMatch>, AppError> {
    let norm = normalize_email(email);
    let domain = extract_domain(&norm).unwrap_or("");
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT pattern, kind FROM suppressions
             WHERE (kind = 'address' AND pattern = ?1)
                OR (kind = 'domain' AND pattern = ?2)
             ORDER BY CASE kind WHEN 'address' THEN 0 ELSE 1 END
             LIMIT 1",
            params![norm, domain],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.map(|(pat, kind)| {
        if kind == "address" {
            SuppressionMatch::Address(pat)
        } else {
            SuppressionMatch::Domain(pat)
        }
    }))
}

// ─── Campaign CRUD ────────────────────────────────────────────────────────────

/// A change starts here, before it reads anything. What it may do depends on where the
/// campaign stands, and an approval landing between the read and the write would let the
/// change through as if the campaign were still a draft.
fn write_lock(conn: &Connection) -> Result<rusqlite::Transaction<'_>, AppError> {
    Ok(rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?)
}

pub fn create_campaign(
    conn: &Connection,
    input: CreateCampaignInput,
    actor: &str,
) -> Result<CampaignDetail, AppError> {
    let name = input.name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(AppError::General(
            "campaign name must be 1..=200 characters".into(),
        ));
    }
    let account = resolve_account_by_id_or_email(conn, &input.account_id)?;
    if !account.campaign_sender {
        return Err(AppError::General(format!(
            "account '{}' is not enabled as a campaign sender (enable it in Desktop Settings → Campaigns)",
            account.email
        )));
    }

    let declared_slots =
        validate_declared_slots(&input.slots).map_err(|e| AppError::General(e.to_string()))?;
    let canonical_steps: Vec<CanonicalStep> = input
        .steps
        .iter()
        .map(|s| CanonicalStep {
            step_order: s.step_order,
            subject_template: s
                .subject_template
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(String::from),
            body_template: s.body_template.clone(),
            delay_days: s.delay_days,
            delay_seconds_override: s.delay_seconds_override,
        })
        .collect();
    validate_steps_against_slots(&declared_slots, &canonical_steps)
        .map_err(|e| AppError::General(e.to_string()))?;

    let daily_cap = input.daily_cap.unwrap_or(DEFAULT_DAILY_CAP);
    let min_gap = input.min_gap_seconds.unwrap_or(DEFAULT_MIN_GAP_SECONDS);
    let max_gap = input.max_gap_seconds.unwrap_or(DEFAULT_MAX_GAP_SECONDS.max(min_gap));
    let window_days = input
        .window_days
        .unwrap_or_else(|| DEFAULT_WINDOW_DAYS.to_string());
    let window_start_hour = input.window_start_hour.unwrap_or(DEFAULT_WINDOW_START_HOUR);
    let window_end_hour = input.window_end_hour.unwrap_or(DEFAULT_WINDOW_END_HOUR);
    let approval_ttl_days = input.approval_ttl_days.unwrap_or(DEFAULT_APPROVAL_TTL_DAYS);
    let start_date = match input.start_date.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(raw) => Some(
            validate_new_start_date(raw, Local::now().date_naive())
                .map_err(AppError::General)?
                .to_string(),
        ),
        None => None,
    };

    validate_limits(
        daily_cap,
        min_gap,
        max_gap,
        &window_days,
        window_start_hour,
        window_end_hour,
        approval_ttl_days,
    )
    .map_err(AppError::General)?;

    let id = format!("cmp_{}", uuid::Uuid::new_v4().simple());
    let slots_json =
        serde_json::to_string(&declared_slots).map_err(|e| AppError::General(e.to_string()))?;

    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO campaigns (
            id, name, account_id, status, slots_json,
            daily_cap, min_gap_seconds, max_gap_seconds,
            window_days, window_start_hour, window_end_hour,
            approval_ttl_days, created_by, start_date
        ) VALUES (?1, ?2, ?3, 'draft', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            id,
            name,
            account.id,
            slots_json,
            daily_cap,
            min_gap,
            max_gap,
            window_days,
            window_start_hour,
            window_end_hour,
            approval_ttl_days,
            actor,
            start_date,
        ],
    )?;

    for step in &canonical_steps {
        tx.execute(
            "INSERT INTO campaign_steps (
                campaign_id, step_order, subject_template, body_template, delay_days, delay_seconds_override
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                step.step_order,
                step.subject_template,
                step.body_template,
                step.delay_days,
                step.delay_seconds_override,
            ],
        )?;
    }

    log_event(
        &tx,
        &id,
        "campaign_created",
        actor,
        &serde_json::json!({
            "name": name,
            "sender": account.email,
            "steps": canonical_steps.len(),
            "daily_cap": daily_cap,
            "start_date": start_date,
        }),
    )?;
    tx.commit()?;

    get_campaign_detail(conn, &id)?
        .ok_or_else(|| AppError::General("created campaign disappeared".into()))
}

pub fn update_campaign(
    conn: &Connection,
    campaign_id: &str,
    input: UpdateCampaignInput,
    actor: &str,
) -> Result<CampaignDetail, AppError> {
    let tx = write_lock(conn)?;
    let existing = get_campaign_detail(conn, campaign_id)?
        .ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;
    let s = &existing.summary;
    if (input.steps.is_some() || input.slots.is_some()) && studio::load(conn,campaign_id)?.is_some(){
        return Err(AppError::General("Experiment copy is frozen".into()));
    }
    if matches!(s.status.as_str(), "stopped" | "completed") {
        return Err(AppError::General(format!(
            "cannot edit a {} campaign",
            s.status
        )));
    }

    let new_name = input
        .name
        .as_deref()
        .map(str::trim)
        .unwrap_or(&s.name)
        .to_string();
    if new_name.is_empty() || new_name.len() > 200 {
        return Err(AppError::General(
            "campaign name must be 1..=200 characters".into(),
        ));
    }

    let new_slots = match &input.slots {
        Some(sl) => {
            validate_declared_slots(sl).map_err(|e| AppError::General(e.to_string()))?
        }
        None => s.slots.clone(),
    };

    let new_steps: Vec<CanonicalStep> = match &input.steps {
        Some(st) => st
            .iter()
            .map(|step| CanonicalStep {
                step_order: step.step_order,
                subject_template: step
                    .subject_template
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(String::from),
                body_template: step.body_template.clone(),
                delay_days: step.delay_days,
                delay_seconds_override: step.delay_seconds_override,
            })
            .collect(),
        None => existing.steps.iter().map(CampaignStep::to_canonical).collect(),
    };
    validate_steps_against_slots(&new_slots, &new_steps)
        .map_err(|e| AppError::General(e.to_string()))?;

    let new_daily_cap = input.daily_cap.unwrap_or(s.daily_cap);
    let new_min_gap = input.min_gap_seconds.unwrap_or(s.min_gap_seconds);
    let new_max_gap = input.max_gap_seconds.unwrap_or(s.max_gap_seconds);
    let new_window_days = input
        .window_days
        .clone()
        .unwrap_or_else(|| s.window_days.clone());
    let new_window_start = input.window_start_hour.unwrap_or(s.window_start_hour);
    let new_window_end = input.window_end_hour.unwrap_or(s.window_end_hour);
    let new_ttl = input.approval_ttl_days.unwrap_or(s.approval_ttl_days);

    // Agents may never raise limits above ceilings (validate_limits enforces hard ceilings),
    // and may not silently raise limits on an already-approved campaign without triggering
    // re-approval. In fact, spec says "no MCP tool ... raises a limit": when actor == "agent"
    // and campaign is non-draft (or has an approval), forbid raising daily_cap or shrinking
    // min_gap_seconds or extending approval_ttl_days!
    if actor == "agent" && s.status != "draft" {
        if new_daily_cap > s.daily_cap {
            return Err(AppError::General(
                "agents cannot raise daily_cap on an approved campaign".into(),
            ));
        }
        if new_min_gap < s.min_gap_seconds {
            return Err(AppError::General(
                "agents cannot lower min_gap_seconds on an approved campaign".into(),
            ));
        }
        if new_ttl > s.approval_ttl_days {
            return Err(AppError::General(
                "agents cannot extend approval_ttl_days on an approved campaign".into(),
            ));
        }
    }

    validate_limits(
        new_daily_cap,
        new_min_gap,
        new_max_gap,
        &new_window_days,
        new_window_start,
        new_window_end,
        new_ttl,
    )
    .map_err(AppError::General)?;

    let old_steps_hash = existing.steps_sha256.clone();
    let new_steps_hash = compute_steps_sha256(&new_steps);
    let content_or_limits_changed = old_steps_hash != new_steps_hash
        || new_slots != s.slots
        || new_daily_cap != s.daily_cap
        || new_min_gap != s.min_gap_seconds
        || new_max_gap != s.max_gap_seconds
        || new_window_days != s.window_days
        || new_window_start != s.window_start_hour
        || new_window_end != s.window_end_hour
        || new_ttl != s.approval_ttl_days;

    let trigger_reapproval = s.status != "draft" && content_or_limits_changed;

    let slots_json =
        serde_json::to_string(&new_slots).map_err(|e| AppError::General(e.to_string()))?;
    if trigger_reapproval {
        tx.execute(
            "UPDATE campaigns SET
                name = ?2, slots_json = ?3,
                daily_cap = ?4, min_gap_seconds = ?5, max_gap_seconds = ?6,
                window_days = ?7, window_start_hour = ?8, window_end_hour = ?9,
                approval_ttl_days = ?10,
                status = 'paused', needs_reapproval = 1, reapproval_kind = 'full',
                pause_reason = 'needs_reapproval', updated_at = datetime('now')
             WHERE id = ?1",
            params![
                campaign_id,
                new_name,
                slots_json,
                new_daily_cap,
                new_min_gap,
                new_max_gap,
                new_window_days,
                new_window_start,
                new_window_end,
                new_ttl,
            ],
        )?;
    } else {
        tx.execute(
            "UPDATE campaigns SET
                name = ?2, slots_json = ?3,
                daily_cap = ?4, min_gap_seconds = ?5, max_gap_seconds = ?6,
                window_days = ?7, window_start_hour = ?8, window_end_hour = ?9,
                approval_ttl_days = ?10,
                updated_at = datetime('now')
             WHERE id = ?1",
            params![
                campaign_id,
                new_name,
                slots_json,
                new_daily_cap,
                new_min_gap,
                new_max_gap,
                new_window_days,
                new_window_start,
                new_window_end,
                new_ttl,
            ],
        )?;
    }

    if input.steps.is_some() {
        tx.execute(
            "DELETE FROM campaign_steps WHERE campaign_id = ?1",
            params![campaign_id],
        )?;
        for step in &new_steps {
            tx.execute(
                "INSERT INTO campaign_steps (
                    campaign_id, step_order, subject_template, body_template, delay_days, delay_seconds_override
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    campaign_id,
                    step.step_order,
                    step.subject_template,
                    step.body_template,
                    step.delay_days,
                    step.delay_seconds_override,
                ],
            )?;
        }
    }

    // If slots changed while in draft, re-validate existing pending recipients for missing slots.
    if s.status == "draft" && input.slots.is_some() {
        for r in &existing.recipients {
            if r.status == "pending" {
                if let Err(missing) = check_recipient_slots(&new_slots, &r.slots) {
                    tx.execute(
                        "UPDATE campaign_recipients SET status = 'excluded', exclude_reason = ?2, updated_at = datetime('now') WHERE id = ?1",
                        params![r.id, format!("missing_slot:{missing}")],
                    )?;
                }
            }
        }
    }

    log_event(
        &tx,
        campaign_id,
        if trigger_reapproval {
            "campaign_updated_reapproval_required"
        } else {
            "campaign_updated"
        },
        actor,
        &serde_json::json!({
            "steps_sha256": new_steps_hash,
            "triggered_reapproval": trigger_reapproval,
        }),
    )?;
    tx.commit()?;

    get_campaign_detail(conn, campaign_id)?
        .ok_or_else(|| AppError::General("updated campaign disappeared".into()))
}

pub fn add_recipients(
    conn: &Connection,
    campaign_id: &str,
    rows: &[RecipientInput],
    actor: &str,
) -> Result<AddRecipientsResult, AppError> {
    if rows.is_empty() {
        let fp = compute_campaign_fingerprints(conn, campaign_id)?;
        return Ok(AddRecipientsResult {
            added: 0,
            excluded: vec![],
            triggered_reapproval: false,
            list_sha256: fp.list_sha256,
        });
    }
    let tx = write_lock(conn)?;
    let detail = get_campaign_detail(conn, campaign_id)?
        .ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;
    let s = &detail.summary;
    if matches!(s.status.as_str(), "stopped" | "completed") {
        return Err(AppError::General(format!(
            "cannot add recipients to a {} campaign",
            s.status
        )));
    }

    if studio::load(conn,campaign_id)?.is_some(){return Err(AppError::General("Experiment enrollment is frozen".into()));}
    // Collect emails already in this campaign (non-duplicate rows).
    let mut seen_emails: HashSet<String> = detail
        .recipients
        .iter()
        .filter(|r| r.exclude_reason.as_deref() != Some("duplicate"))
        .map(|r| normalize_email(&r.email))
        .collect();

    // Collect emails previously emailed from this sender account (Sent folders + campaign_sends).
    let previously_emailed = load_previously_emailed_set(conn, &s.account_id)?;

    let mut added = 0usize;
    let mut excluded_report = Vec::new();

    for row in rows {
        let norm_email = normalize_email(&row.email);
        let clean_slots: BTreeMap<String, String> = row
            .slots
            .iter()
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        let slots_json =
            serde_json::to_string(&clean_slots).map_err(|e| AppError::General(e.to_string()))?;

        if !is_valid_email(&norm_email) {
            let stored = if norm_email.is_empty() {
                "(empty)".to_string()
            } else {
                norm_email.clone()
            };
            // Store invalid row as excluded (unless identical invalid string already stored).
            if !seen_emails.contains(&stored) {
                tx.execute(
                    "INSERT INTO campaign_recipients (campaign_id, email, slots_json, status, exclude_reason)
                     VALUES (?1, ?2, ?3, 'excluded', 'invalid_address')",
                    params![campaign_id, stored, slots_json],
                )?;
                seen_emails.insert(stored.clone());
            }
            excluded_report.push(ExcludedRecipientReport {
                email: stored,
                reason: "invalid_address".into(),
            });
            continue;
        }

        if seen_emails.contains(&norm_email) {
            tx.execute(
                "INSERT INTO campaign_recipients (campaign_id, email, slots_json, status, exclude_reason)
                 VALUES (?1, ?2, ?3, 'excluded', 'duplicate')",
                params![campaign_id, norm_email, slots_json],
            )?;
            excluded_report.push(ExcludedRecipientReport {
                email: norm_email,
                reason: "duplicate".into(),
            });
            continue;
        }
        seen_emails.insert(norm_email.clone());

        if let Some(sup) = check_suppressed(&tx, &norm_email)? {
            let reason = sup.exclude_reason().to_string();
            tx.execute(
                "INSERT INTO campaign_recipients (campaign_id, email, slots_json, status, exclude_reason)
                 VALUES (?1, ?2, ?3, 'excluded', ?4)",
                params![campaign_id, norm_email, slots_json, reason],
            )?;
            excluded_report.push(ExcludedRecipientReport {
                email: norm_email,
                reason,
            });
            continue;
        }

        if previously_emailed.contains(&norm_email) {
            tx.execute(
                "INSERT INTO campaign_recipients (campaign_id, email, slots_json, status, exclude_reason)
                 VALUES (?1, ?2, ?3, 'excluded', 'previously_emailed')",
                params![campaign_id, norm_email, slots_json],
            )?;
            excluded_report.push(ExcludedRecipientReport {
                email: norm_email,
                reason: "previously_emailed".into(),
            });
            continue;
        }

        if let Err(missing_slot) = check_recipient_slots(&s.slots, &clean_slots) {
            let reason = format!("missing_slot:{missing_slot}");
            tx.execute(
                "INSERT INTO campaign_recipients (campaign_id, email, slots_json, status, exclude_reason)
                 VALUES (?1, ?2, ?3, 'excluded', ?4)",
                params![campaign_id, norm_email, slots_json, reason],
            )?;
            excluded_report.push(ExcludedRecipientReport {
                email: norm_email,
                reason,
            });
            continue;
        }

        tx.execute(
            "INSERT INTO campaign_recipients (campaign_id, email, slots_json, status, exclude_reason, approved_at)
             VALUES (?1, ?2, ?3, 'pending', NULL, NULL)",
            params![campaign_id, norm_email, slots_json],
        )?;
        added += 1;
    }

    let triggered_reapproval = s.status != "draft" && added > 0;
    if triggered_reapproval {
        // `s` was read before this transaction. An edit saved since may have asked for a
        // full approval, and that must not shrink back to the new people only.
        tx.execute(
            "UPDATE campaigns
             SET status = 'paused', needs_reapproval = 1,
                 reapproval_kind = CASE reapproval_kind WHEN 'full' THEN 'full' ELSE 'delta' END,
                 pause_reason = 'needs_reapproval', updated_at = datetime('now')
             WHERE id = ?1",
            params![campaign_id],
        )?;
    }

    log_event(
        &tx,
        campaign_id,
        "recipients_added",
        actor,
        &serde_json::json!({
            "added": added,
            "excluded": excluded_report.len(),
            "triggered_reapproval": triggered_reapproval,
        }),
    )?;
    tx.commit()?;

    let fp = compute_campaign_fingerprints(conn, campaign_id)?;
    Ok(AddRecipientsResult {
        added,
        excluded: excluded_report,
        triggered_reapproval,
        list_sha256: fp.list_sha256,
    })
}

/// Always allowed (safe direction). In `draft`, deletes the rows; in non-draft,
/// marks eligible rows `excluded` (`exclude_reason = 'removed'`) so already-approved
/// rows keep the list fingerprint intact for the remaining recipients.
/// Someone already left out stays on record: deleting that row would let the same
/// address be added again, after a person was told they get nothing.
pub fn remove_recipients(
    conn: &Connection,
    campaign_id: &str,
    emails: &[String],
    actor: &str,
) -> Result<usize, AppError> {
    let tx = write_lock(conn)?;
    let status: String = conn
        .query_row(
            "SELECT status FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;

    let mut removed = 0usize;
    for raw in emails {
        let norm = normalize_email(raw);
        if norm.is_empty() {
            continue;
        }
        let changed = if status == "draft" {
            tx.execute(
                "DELETE FROM campaign_recipients WHERE campaign_id = ?1 AND email = ?2
                   AND NOT (status = 'excluded' AND coalesce(exclude_reason, '') = 'removed')",
                params![campaign_id, norm],
            )?
        } else {
            // If the row was never approved (e.g. pending delta row), we can delete it;
            // if already approved, mark it excluded so the remaining approved list hash stays valid.
            let del_unapproved = tx.execute(
                "DELETE FROM campaign_recipients
                 WHERE campaign_id = ?1 AND email = ?2 AND approved_at IS NULL
                   AND NOT (status = 'excluded' AND coalesce(exclude_reason, '') = 'removed')",
                params![campaign_id, norm],
            )?;
            let mark_approved = tx.execute(
                "UPDATE campaign_recipients
                 SET status = 'excluded', exclude_reason = 'removed', updated_at = datetime('now')
                 WHERE campaign_id = ?1 AND email = ?2 AND approved_at IS NOT NULL
                   AND status IN ('pending', 'active')",
                params![campaign_id, norm],
            )?;
            del_unapproved + mark_approved
        };
        removed += changed;
    }

    if removed > 0 {
        log_event(
            &tx,
            campaign_id,
            "recipients_removed",
            actor,
            &serde_json::json!({ "removed": removed }),
        )?;
    }
    tx.commit()?;
    Ok(removed)
}

// ─── Fingerprints & Preview ───────────────────────────────────────────────────

pub fn compute_campaign_fingerprints(
    conn: &Connection,
    campaign_id: &str,
) -> Result<CampaignFingerprints, AppError> {
    let steps = load_steps(conn, campaign_id)?;
    let canonical_steps: Vec<CanonicalStep> =
        steps.iter().map(CampaignStep::to_canonical).collect();
    let steps_sha256 = studio::digest(conn, campaign_id, compute_steps_sha256(&canonical_steps))?;

    let mut stmt = conn.prepare(
        "SELECT email, slots_json, status, approved_at
         FROM campaign_recipients
         WHERE campaign_id = ?1 AND (status != 'excluded' OR approved_at IS NOT NULL)",
    )?;
    let mut canonical_recipients = Vec::new();
    let mut eligible_count = 0i32;
    let mut delta_new_count = 0i32;

    let rows = stmt.query_map(params![campaign_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    for row in rows {
        let (email, slots_json, status, approved_at) = row?;
        let slots: BTreeMap<String, String> = serde_json::from_str(&slots_json).unwrap_or_default();
        if status != "excluded" {
            eligible_count += 1;
            if approved_at.is_none() {
                delta_new_count += 1;
            }
        }
        canonical_recipients.push(CanonicalRecipient { email, slots });
    }

    let list_sha256 = compute_list_sha256(&canonical_recipients);
    Ok(CampaignFingerprints {
        steps_sha256,
        list_sha256,
        eligible_count,
        delta_new_count,
    })
}

pub fn preview_campaign(
    conn: &Connection,
    campaign_id: &str,
    sample_count: usize,
    seed: Option<u64>,
) -> Result<CampaignPreview, AppError> {
    render_preview(conn, campaign_id, sample_count, seed, None)
}

fn render_preview(
    conn: &Connection,
    campaign_id: &str,
    sample_count: usize,
    seed: Option<u64>,
    proposed: Option<studio::Plan>,
) -> Result<CampaignPreview, AppError> {
    let mut detail = get_campaign_detail(conn, campaign_id)?
        .ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;
    let plan = if let Some(plan) = proposed {
        // Project the exact stored bytes and schedule without taking a writer lock.
        studio::project(conn, &mut detail, &plan)?;
        let editing = edits::waiting_ids(conn, campaign_id)?;
        detail.email_check = email_check::summary(
            conn,
            &editing,
            &detail.summary.slots,
            &detail.steps,
            &detail.recipients,
            Some(&plan),
            true,
        )?;
        Some(plan)
    } else {
        studio::load(conn, campaign_id)?
    };
    let s = &detail.summary;
    let account = accounts::get_by_id(conn, &s.account_id)?
        .ok_or_else(|| AppError::General("sender account not found".into()))?;
    let postal_address = get_postal_address(conn)?;
    let (sender_display_name, sender_signature) = load_account_identity(conn, &account)?;

    let is_delta = s.needs_reapproval && s.reapproval_kind.as_deref() == Some("delta");

    // Pick eligible pool (for delta approvals, prioritize the newly added unapproved recipients).
    let all_eligible: Vec<&CampaignRecipient> = detail
        .recipients
        .iter()
        .filter(|r| r.status != "excluded")
        .collect();
    let delta_new: Vec<&CampaignRecipient> = all_eligible
        .iter()
        .copied()
        .filter(|r| r.approved_at.is_none())
        .collect();
    let previously_approved_count = (all_eligible.len() - delta_new.len()) as i32;

    let sample_pool: &[&CampaignRecipient] = if is_delta && !delta_new.is_empty() {
        &delta_new
    } else {
        &all_eligible
    };

    let sender_display_name=plan.as_ref().map(|p|p.sender_name.clone()).or(sender_display_name);
    let mut selected = if let Some(p)=plan.as_ref(){
        let mut examples=BTreeMap::new();
        for r in sample_pool.iter().filter(|r|matches!(r.status.as_str(),"pending"|"active")){
            let label=p.assignments.get(&r.id).map(|a|format!("{} · {}",a.variant,a.timezone)).unwrap_or_else(||"Original".into());
            examples.entry(p.assignments.get(&r.id).map(|a|a.variant.clone()).unwrap_or_else(||"Original".into())).or_insert((label,*r));
        }
        examples.into_values().collect()
    }else{select_preview_samples(sample_pool, sample_count.max(1), seed)};
    for rid in edits::unapproved(conn, campaign_id)?.into_iter().take(10) {
        let waiting = |r: &&&CampaignRecipient| r.id == rid && matches!(r.status.as_str(), "pending" | "active");
        if let Some(r) = all_eligible.iter().find(waiting) {
            if selected.iter().all(|(_, shown)| shown.id != rid) {
                selected.push(("Edited".into(), *r));
            }
        }
    }
    let canonical_steps: Vec<CanonicalStep> = detail
        .steps
        .iter()
        .map(CampaignStep::to_canonical)
        .collect();
    let preview_postal = s.show_postal_address.then(|| {
        postal_address
            .as_deref()
            .unwrap_or("[Postal address not set — configure in Settings → Campaigns]")
    });
    let unsub_hdr = list_unsubscribe_header(&account.email);

    let mut samples = Vec::new();
    for (label, recipient) in selected {
        let mut rendered_steps = Vec::new();
        let mut step1_subj = String::new();
        for base in &canonical_steps {
            let step=&studio::step(plan.as_ref(),recipient.id,base.clone());
            let subj = if step.step_order == 1 {
                let s1 = render_template(
                    step.subject_template.as_deref().unwrap_or(""),
                    &s.slots,
                    &recipient.slots,
                )
                .map_err(|e| AppError::General(e.to_string()))?;
                step1_subj = s1.clone();
                s1
            } else {
                render_step_subject(step, &step1_subj, &s.slots, &recipient.slots)
                    .map_err(|e| AppError::General(e.to_string()))?
            };
            let body_raw = render_template(&step.body_template, &s.slots, &recipient.slots)
                .map_err(|e| AppError::General(e.to_string()))?;
            let body_plain =
                compose_campaign_plain_body(&body_raw, sender_signature.as_deref(), preview_postal);
            let body_html =
                compose_campaign_html_body(&body_raw, sender_signature.as_deref(), preview_postal);
            rendered_steps.push(RenderedSampleStep {
                step_order: step.step_order,
                delay_days: step.delay_days,
                subject: subj,
                body_plain,
                body_html,
                list_unsubscribe: unsub_hdr.clone(),
                threaded_reply: step.step_order > 1,
            });
        }
        samples.push(RenderedSample {
            label,
            email: recipient.email.clone(),
            slots: recipient.slots.clone(),
            is_delta_new: recipient.approved_at.is_none(),
            steps: rendered_steps,
        });
    }

    // Group exclusions by reason.
    let mut excl_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut excluded_total = 0usize;
    for r in &detail.recipients {
        if r.status == "excluded" {
            excluded_total += 1;
            let reason = r
                .exclude_reason
                .clone()
                .unwrap_or_else(|| "excluded".into());
            excl_map.entry(reason).or_default().push(r.email.clone());
        }
    }
    let exclusions: Vec<ExclusionGroup> = excl_map
        .into_iter()
        .map(|(reason, emails)| ExclusionGroup {
            count: emails.len(),
            reason,
            emails,
        })
        .collect();

    let mut blockers = Vec::new();
    if postal_address.is_none() {
        blockers.push(
            "A postal address is required by CAN-SPAM before any campaign can be approved."
                .into(),
        );
    }
    if !account.campaign_sender {
        blockers.push(format!(
            "Sender account {} is not marked as a campaign account in Settings → Campaigns.",
            account.email
        ));
    }
    if all_eligible.is_empty() {
        blockers.push("No eligible recipients to send to.".into());
    }
    if detail.steps.is_empty() {
        blockers.push("Campaign has no steps.".into());
    }

    let estimated_expiry = approval_expiry(
        Utc::now(),
        s.start_date.as_deref(),
        s.window_start_hour,
        s.approval_ttl_days,
    )
    .to_rfc3339();

    Ok(CampaignPreview {
        review_sha256: None,
        forecast: detail.performance.forecast,
        email_check: detail.email_check,
        campaign_id: s.id.clone(),
        campaign_name: s.name.clone(),
        status: s.status.clone(),
        sender_account_id: account.id,
        sender_email: account.email,
        sender_display_name,
        sender_is_campaign_account: account.campaign_sender,
        postal_address,
        show_postal_address: s.show_postal_address,
        steps: detail.steps,
        samples,
        eligible_count: all_eligible.len() as i32,
        delta_new_count: delta_new.len() as i32,
        previously_approved_count,
        excluded_total,
        exclusions,
        daily_cap: s.daily_cap,
        sends_today_account: s.counts.sends_today_account,
        min_gap_seconds: s.min_gap_seconds,
        max_gap_seconds: s.max_gap_seconds,
        window_days: s.window_days.clone(),
        window_start_hour: s.window_start_hour,
        window_end_hour: s.window_end_hour,
        approval_ttl_days: s.approval_ttl_days,
        estimated_expiry,
        start_date: s.start_date.clone(),
        steps_sha256: detail.steps_sha256,
        terms_sha256: detail.terms_sha256,
        list_sha256: detail.list_sha256,
        needs_reapproval: s.needs_reapproval,
        reapproval_kind: s.reapproval_kind.clone(),
        blockers,
    })
}

fn select_preview_samples<'a>(
    pool: &[&'a CampaignRecipient],
    count: usize,
    seed: Option<u64>,
) -> Vec<(String, &'a CampaignRecipient)> {
    if pool.is_empty() {
        return vec![];
    }
    if count == 3 && pool.len() >= 3 {
        let first_idx = 0usize;
        let last_idx = pool.len() - 1;
        let mid_span = (pool.len() - 2) as u64;
        let s = seed.unwrap_or_else(|| {
            Utc::now()
                .timestamp_nanos_opt()
                .unwrap_or(1)
                .unsigned_abs()
        });
        let rand_idx = 1 + (s % mid_span) as usize;
        return vec![
            ("First".into(), pool[first_idx]),
            ("Last".into(), pool[last_idx]),
            ("Random".into(), pool[rand_idx]),
        ];
    }
    if pool.len() <= count {
        return pool
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let label = if i == 0 {
                    "First".into()
                } else if i + 1 == pool.len() {
                    "Last".into()
                } else {
                    format!("Sample {}", i + 1)
                };
                (label, *r)
            })
            .collect();
    }
    // General N > 3: take First, Last, then evenly spread middle items.
    let mut out = Vec::with_capacity(count);
    out.push(("First".into(), pool[0]));
    if count >= 2 {
        out.push(("Last".into(), pool[pool.len() - 1]));
    }
    let middle_needed = count.saturating_sub(2);
    let step = (pool.len() - 2) as f64 / (middle_needed as f64 + 1.0);
    let mut used: HashSet<usize> = [0, pool.len() - 1].into_iter().collect();
    for k in 1..=middle_needed {
        let mut idx = (1.0 + step * (k as f64)).floor() as usize;
        idx = idx.clamp(1, pool.len() - 2);
        while used.contains(&idx) && idx + 1 < pool.len() - 1 {
            idx += 1;
        }
        if used.insert(idx) {
            out.push((format!("Sample {}", k + 1), pool[idx]));
        }
    }
    out
}

// ─── Human-Only Approval / Resume & Pause / Stop ──────────────────────────────

/// What was on screen when a person said yes. Approving or resuming names all of it,
/// and refuses when any of it is no longer true.
#[derive(Debug, Clone, Copy)]
pub struct Reviewed<'a> {
    pub steps_sha256: &'a str,
    pub list_sha256: &'a str,
    pub terms_sha256: &'a str,
    /// The version of a staged plan, when the campaign has one.
    pub review_sha256: Option<&'a str>,
}

/// The rest of what a person agrees to: when it sends and how much, who it is from, the
/// address it prints, and where the campaign stood. The other two fingerprints cover only
/// the words and the people.
///
/// Sending, and editing one email, happen by themselves under an approval, so neither
/// changes this: `approved` and `sending` read the same, and the approval counts by when it
/// was given and when it ends, which an edit copies. A paused campaign also names the pause itself, so resuming
/// one never ends the next.
fn terms_sha256(conn: &Connection, s: &CampaignSummary) -> Result<String, AppError> {
    let (name, signature) = match accounts::get_by_id(conn, &s.account_id)? {
        Some(account) => load_account_identity(conn, &account)?,
        None => (None, None),
    };
    let status = if s.status == "sending" { "approved" } else { &s.status };
    let paused = if s.status == "paused" {
        let pause: Option<i64> = conn.query_row(
            "SELECT MAX(id) FROM campaign_events WHERE campaign_id=?1 AND event_type='campaign_paused'",
            [&s.id],
            |r| r.get(0),
        )?;
        Some((&s.pause_reason, pause))
    } else {
        None
    };
    let terms = serde_json::json!([
        "terms-v1",
        [s.start_date, s.window_days],
        [s.daily_cap, s.min_gap_seconds, s.max_gap_seconds, s.window_start_hour, s.window_end_hour, s.approval_ttl_days],
        [Some(&s.account_id), Some(&s.sender_email), name.as_ref(), signature.as_ref()],
        s.sender_is_campaign_account,
        [s.show_postal_address.then(|| get_postal_address(conn)).transpose()?.flatten()],
        status,
        s.needs_reapproval,
        s.reapproval_kind,
        s.latest_approval.as_ref().map(|a| [&a.created_at, &a.expires_at]),
        paused,
    ]);
    Ok(cxmail_core::campaigns::sha256_hex(terms.to_string().as_bytes()))
}

/// Refuse unless the terms are still the ones on screen. Call it inside the transaction
/// that acts on them.
pub fn require_terms(conn: &Connection, campaign_id: &str, seen: &str) -> Result<(), AppError> {
    if current_terms(conn, campaign_id)? != seen.trim().to_ascii_lowercase() {
        return Err(AppError::General(
            "fingerprint_mismatch: the schedule, the sender or the campaign’s status changed since you opened this, so nothing was approved".into(),
        ));
    }
    Ok(())
}

/// Approve on the terms that stand now. For tests: every screen names the terms it showed
/// (`approve_reviewed_campaign`).
#[doc(hidden)]
pub fn approve_campaign(
    conn: &mut Connection,
    campaign_id: &str,
    expected_steps_sha256: &str,
    expected_list_sha256: &str,
    surface: &str,
) -> Result<CampaignApproval, AppError> {
    let terms = current_terms(conn, campaign_id)?;
    let seen = Reviewed {
        steps_sha256: expected_steps_sha256,
        list_sha256: expected_list_sha256,
        terms_sha256: &terms,
        review_sha256: None,
    };
    approve_reviewed_campaign(conn, campaign_id, seen, surface)
}

fn current_terms(conn: &Connection, campaign_id: &str) -> Result<String, AppError> {
    match get_campaign_summary(conn, campaign_id)? {
        Some(now) => terms_sha256(conn, &now),
        None => Err(AppError::General(format!("campaign '{campaign_id}' not found"))),
    }
}

/// Record a human approval of exactly what the person reviewed. Only wired to desktop IPC
/// and `cxmail-mcp remote campaign-approve`, NEVER exposed as an MCP tool.
pub fn approve_reviewed_campaign(
    conn: &mut Connection,
    campaign_id: &str,
    seen: Reviewed<'_>,
    surface: &str,
) -> Result<CampaignApproval, AppError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let approval = approve_locked(&tx, campaign_id, seen, surface)?;
    tx.commit()?;
    Ok(approval)
}

fn approve_locked(
    tx: &rusqlite::Transaction<'_>,
    campaign_id: &str,
    seen: Reviewed<'_>,
    surface: &str,
) -> Result<CampaignApproval, AppError> {
    let version = seen.review_sha256;
    if !matches!(surface, "desktop" | "remote") {
        return Err(AppError::General(format!(
            "approval surface must be 'desktop' or 'remote', got '{surface}'"
        )));
    }

    // Remote must name the version of a staged plan it showed. Any screen that
    // names one is held to it.
    let must_name = surface == "remote" && studio::load(tx, campaign_id)?.is_some();
    if (must_name || version.is_some())
        && version != Some(studio::review_version(tx, campaign_id)?.as_str())
    {
        return Err(AppError::General("fingerprint_mismatch: reload the campaign".into()));
    }
    let postal = get_postal_address(&tx)?;
    if postal.is_none() {
        return Err(AppError::General(
            "cannot approve campaign: no CAN-SPAM postal address is set in Settings → Campaigns"
                .into(),
        ));
    }

    let row: Option<(
        String,
        String,
        i32,
        i32,
        i32,
        String,
        i32,
        i32,
        i32,
        i32,
        Option<String>,
        Option<String>,
    )> = tx
        .query_row(
            "SELECT status, account_id, daily_cap, min_gap_seconds, max_gap_seconds,
                    window_days, window_start_hour, window_end_hour, approval_ttl_days,
                    needs_reapproval, reapproval_kind, start_date
             FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                ))
            },
        )
        .optional()?;
    let (
        status,
        account_id,
        daily_cap,
        min_gap_seconds,
        max_gap_seconds,
        window_days,
        window_start_hour,
        window_end_hour,
        approval_ttl_days,
        needs_reapproval,
        reapproval_kind,
        start_date,
    ) = row.ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;

    if matches!(status.as_str(), "stopped" | "completed") {
        return Err(AppError::General(format!(
            "cannot approve a {status} campaign"
        )));
    }

    let account = accounts::get_by_id(tx, &account_id)?
        .ok_or_else(|| AppError::General("sender account not found".into()))?;
    if !account.campaign_sender {
        return Err(AppError::General(format!(
            "sender account '{}' is not enabled as a campaign account",
            account.email
        )));
    }

    let fp = compute_campaign_fingerprints(tx, campaign_id)?;
    if fp.eligible_count <= 0 {
        return Err(AppError::General(
            "cannot approve campaign with 0 eligible recipients".into(),
        ));
    }

    let exp_steps = seen.steps_sha256.trim().to_ascii_lowercase();
    let exp_list = seen.list_sha256.trim().to_ascii_lowercase();
    if fp.steps_sha256 != exp_steps || fp.list_sha256 != exp_list {
        return Err(AppError::General(format!(
            "fingerprint_mismatch: campaign changed since preview (expected steps={} list={}, current steps={} list={})",
            exp_steps, exp_list, fp.steps_sha256, fp.list_sha256
        )));
    }
    require_terms(tx, campaign_id, seen.terms_sha256)?;

    let approval_kind = if needs_reapproval != 0 && reapproval_kind.as_deref() == Some("delta") {
        "delta"
    } else {
        "full"
    };
    let approved_count = if approval_kind == "delta" {
        fp.delta_new_count.max(1)
    } else {
        fp.eligible_count
    };

    let now = Utc::now();
    let now_iso = now.to_rfc3339();
    let expires_at = approval_expiry(
        now,
        start_date.as_deref(),
        window_start_hour,
        approval_ttl_days,
    )
    .to_rfc3339();

    tx.execute(
        "INSERT INTO campaign_approvals (
            campaign_id, steps_sha256, list_sha256, account_id,
            daily_cap, min_gap_seconds, max_gap_seconds,
            window_days, window_start_hour, window_end_hour,
            expires_at, approver_surface, approval_kind, recipient_count, created_at,
            start_date
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            campaign_id,
            fp.steps_sha256,
            fp.list_sha256,
            account_id,
            daily_cap,
            min_gap_seconds,
            max_gap_seconds,
            window_days,
            window_start_hour,
            window_end_hour,
            expires_at,
            surface,
            approval_kind,
            approved_count,
            now_iso,
            start_date,
        ],
    )?;
    let approval_id = tx.last_insert_rowid();

    // Mark all currently eligible unapproved recipients as approved.
    tx.execute(
        "UPDATE campaign_recipients
         SET approved_at = ?2, updated_at = datetime('now')
         WHERE campaign_id = ?1 AND status != 'excluded' AND approved_at IS NULL",
        params![campaign_id, now_iso],
    )?;

    // Transition to `approved` (or `sending` if sends have already occurred).
    let prior_sends: i64 = tx.query_row(
        "SELECT COUNT(*) FROM campaign_sends WHERE campaign_id = ?1 AND status = 'sent'",
        params![campaign_id],
        |r| r.get(0),
    )?;
    let next_status = if prior_sends > 0 { "sending" } else { "approved" };
    tx.execute(
        "UPDATE campaigns
         SET status = ?2, needs_reapproval = 0, reapproval_kind = NULL,
             pause_reason = NULL, updated_at = datetime('now')
         WHERE id = ?1",
        params![campaign_id, next_status],
    )?;

    log_event(
        tx,
        campaign_id,
        if approval_kind == "delta" {
            "campaign_delta_approved"
        } else {
            "campaign_approved"
        },
        surface,
        &serde_json::json!({
            "approval_id": approval_id,
            "steps_sha256": fp.steps_sha256,
            "list_sha256": fp.list_sha256,
            "recipient_count": approved_count,
            "expires_at": expires_at,
            "start_date": start_date,
        }),
    )?;

    let approval = tx.query_row(
        "SELECT id, campaign_id, steps_sha256, list_sha256, account_id,
                daily_cap, min_gap_seconds, max_gap_seconds,
                window_days, window_start_hour, window_end_hour,
                expires_at, approver_surface, approval_kind, recipient_count, created_at,
                start_date
         FROM campaign_approvals WHERE id = ?1",
        params![approval_id],
        map_approval,
    )?;

    Ok(approval)
}

/// Resume a paused campaign after verifying the person saw the current fingerprints
/// and that the latest approval is still valid and unexpired. HUMAN-ONLY.
pub fn resume_campaign(
    conn: &mut Connection,
    campaign_id: &str,
    seen: Reviewed<'_>,
    surface: &str,
) -> Result<CampaignDetail, AppError> {
    if !matches!(surface, "desktop" | "remote") {
        return Err(AppError::General(format!(
            "resume surface must be 'desktop' or 'remote', got '{surface}'"
        )));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    if get_postal_address(&tx)?.is_none() {
        return Err(AppError::General(
            "cannot resume campaign: no postal address set".into(),
        ));
    }

    let row: Option<(String, String, i32)> = tx
        .query_row(
            "SELECT status, account_id, needs_reapproval FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let (status, account_id, needs_reapproval) =
        row.ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;

    if status != "paused" {
        return Err(AppError::General(format!(
            "campaign is '{status}', only paused campaigns can be resumed"
        )));
    }
    if needs_reapproval != 0 {
        return Err(AppError::General(
            "campaign requires re-approval before resuming".into(),
        ));
    }

    let account = accounts::get_by_id(&tx, &account_id)?
        .ok_or_else(|| AppError::General("sender account not found".into()))?;
    if !account.campaign_sender {
        return Err(AppError::General(format!(
            "sender account '{}' is not enabled as a campaign account",
            account.email
        )));
    }

    let latest = load_latest_approval(&tx, campaign_id)?.ok_or_else(|| {
        AppError::General("campaign has no approval; approve it first".into())
    })?;
    let expires = parse_utc(&latest.expires_at).ok_or_else(|| {
        AppError::General("corrupt approval expires_at timestamp".into())
    })?;
    if expires <= Utc::now() {
        return Err(AppError::General(
            "approval has expired; re-approve the campaign to continue".into(),
        ));
    }

    let fp = compute_campaign_fingerprints(&tx, campaign_id)?;
    let exp_steps = seen.steps_sha256.trim().to_ascii_lowercase();
    let exp_list = seen.list_sha256.trim().to_ascii_lowercase();
    if fp.steps_sha256 != exp_steps
        || fp.list_sha256 != exp_list
        || fp.steps_sha256 != latest.steps_sha256
        || fp.list_sha256 != latest.list_sha256
    {
        return Err(AppError::General(
            "fingerprint_mismatch: campaign changed since approval; re-approve instead".into(),
        ));
    }
    require_terms(&tx, campaign_id, seen.terms_sha256)?;

    let prior_sends: i64 = tx.query_row(
        "SELECT COUNT(*) FROM campaign_sends WHERE campaign_id = ?1 AND status = 'sent'",
        params![campaign_id],
        |r| r.get(0),
    )?;
    let next_status = if prior_sends > 0 { "sending" } else { "approved" };
    tx.execute(
        "UPDATE campaigns
         SET status = ?2, pause_reason = NULL, updated_at = datetime('now')
         WHERE id = ?1",
        params![campaign_id, next_status],
    )?;
    log_event(
        &tx,
        campaign_id,
        "campaign_resumed",
        surface,
        &serde_json::json!({
            "steps_sha256": fp.steps_sha256,
            "list_sha256": fp.list_sha256,
        }),
    )?;
    tx.commit()?;

    get_campaign_detail(conn, campaign_id)?
        .ok_or_else(|| AppError::General("resumed campaign disappeared".into()))
}

/// When a start date's sending day begins, in UTC: `window_start_hour` on that
/// local calendar day. Uses the real local zone (DST-aware), falling back to
/// the current offset for a local time that doesn't exist.
fn start_opens_utc(start: NaiveDate, window_start_hour: i32) -> DateTime<Utc> {
    let naive = start
        .and_hms_opt(window_start_hour.clamp(0, 23) as u32, 0, 0)
        .unwrap_or_else(|| start.and_hms_opt(0, 0, 0).expect("midnight is valid"));
    match Local.from_local_datetime(&naive).earliest() {
        Some(dt) => dt.with_timezone(&Utc),
        None => cxmail_core::campaigns::start_date_opens_at(
            start,
            *Local::now().fixed_offset().offset(),
            window_start_hour,
        )
        .with_timezone(&Utc),
    }
}

/// An approval's expiry: `ttl_days` after the later of `base` (when it was
/// approved) and the start date's opening. A campaign planned three weeks out
/// keeps its full approval window from the day it starts, and clearing the
/// date never renews an old approval, because `base` stays the approval time.
fn approval_expiry(
    base: DateTime<Utc>,
    start_date: Option<&str>,
    window_start_hour: i32,
    ttl_days: i32,
) -> DateTime<Utc> {
    let anchor = start_date
        .and_then(|d| parse_start_date(d).ok())
        .map(|d| start_opens_utc(d, window_start_hour))
        .filter(|opens| *opens > base)
        .unwrap_or(base);
    anchor + Duration::days(ttl_days as i64)
}

/// Set, move or clear a campaign's start date (`specs/campaigns.md` § Start date).
///
/// - Draft: anyone may set, move or clear it.
/// - Approved (any approval on record): a person (`desktop`/`remote`) may set,
///   move or clear it, and the latest approval's expiry is re-anchored to the
///   new date (never past `approval time + ttl` when moved earlier). Every
///   other actor is an agent and may only move it **later**, and only to a day
///   the current approval still covers; it can delay mail, never speed it up
///   or stretch an approval.
/// - Refused once anything was sent or claimed, and on stopped/completed.
pub fn set_campaign_start_date(
    conn: &mut Connection,
    campaign_id: &str,
    start_date: Option<&str>,
    actor: &str,
) -> Result<CampaignDetail, AppError> {
    let is_person = matches!(actor, "desktop" | "remote");
    let today = Local::now().date_naive();
    let new_date = match start_date.map(str::trim).filter(|v| !v.is_empty()) {
        Some(raw) => Some(validate_new_start_date(raw, today).map_err(AppError::General)?),
        None => None,
    };

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let row: Option<(String, Option<String>, i32, i32)> = tx
        .query_row(
            "SELECT status, start_date, window_start_hour, approval_ttl_days
             FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let (status, current_raw, window_start_hour, ttl_days) =
        row.ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;
    if matches!(status.as_str(), "stopped" | "completed") {
        return Err(AppError::General(format!(
            "cannot change the start date of a {status} campaign"
        )));
    }
    let sends_total: i64 = tx.query_row(
        "SELECT COUNT(*) FROM campaign_sends WHERE campaign_id = ?1",
        params![campaign_id],
        |r| r.get(0),
    )?;
    if sends_total > 0 {
        return Err(AppError::General(format!(
            "this campaign has already started sending ({sends_total} sends); pause it instead of changing its start date"
        )));
    }

    let current = current_raw.as_deref().and_then(|d| parse_start_date(d).ok());
    let new_raw = new_date.map(|d| d.to_string());
    if current == new_date && current_raw.as_deref() == new_raw.as_deref() {
        drop(tx);
        return get_campaign_detail(conn, campaign_id)?
            .ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")));
    }

    let latest = load_latest_approval(&tx, campaign_id)?;
    let approved = latest.is_some() && status != "draft";

    if approved && !is_person {
        let Some(new) = new_date else {
            return Err(AppError::General(
                "agents can't clear an approved campaign's start date, because that would send sooner. Chris can clear it in CXMail Desktop or Remote."
                    .into(),
            ));
        };
        if current.is_some_and(|cur| new <= cur) {
            return Err(AppError::General(format!(
                "agents can only move an approved campaign's start date later (currently {}). Chris can bring it earlier in CXMail Desktop or Remote.",
                current.map(|d| d.to_string()).unwrap_or_default()
            )));
        }
        let approval = latest.as_ref().expect("approved implies an approval");
        let expires = parse_utc(&approval.expires_at).ok_or_else(|| {
            AppError::General("corrupt approval expires_at timestamp".into())
        })?;
        if start_opens_utc(new, window_start_hour) >= expires {
            return Err(AppError::General(format!(
                "start date {new} is after this campaign's approval expires ({}); only Chris can move it that far",
                approval.expires_at
            )));
        }
    }

    tx.execute(
        "UPDATE campaigns SET start_date = ?2, updated_at = datetime('now') WHERE id = ?1",
        params![campaign_id, new_raw],
    )?;

    let mut new_expiry: Option<String> = None;
    if approved && is_person {
        let approval = latest.as_ref().expect("approved implies an approval");
        let base = parse_utc(&approval.created_at).unwrap_or_else(Utc::now);
        let expiry =
            approval_expiry(base, new_raw.as_deref(), window_start_hour, ttl_days).to_rfc3339();
        tx.execute(
            "UPDATE campaign_approvals SET expires_at = ?2 WHERE id = ?1",
            params![approval.id, expiry],
        )?;
        new_expiry = Some(expiry);
    }

    log_event(
        &tx,
        campaign_id,
        "campaign_start_date_changed",
        actor,
        &serde_json::json!({
            "old": current_raw,
            "new": new_raw,
            "approval_expires_at": new_expiry,
        }),
    )?;
    tx.commit()?;

    get_campaign_detail(conn, campaign_id)?
        .ok_or_else(|| AppError::General("campaign disappeared".into()))
}

pub fn pause_campaign(
    conn: &Connection,
    campaign_id: &str,
    reason: &str,
    actor: &str,
) -> Result<CampaignDetail, AppError> {
    let tx = write_lock(conn)?;
    let status: String = conn
        .query_row(
            "SELECT status FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;
    if matches!(status.as_str(), "stopped" | "completed") {
        return Err(AppError::General(format!(
            "cannot pause a {status} campaign"
        )));
    }
    tx.execute(
        "UPDATE campaigns SET status = 'paused', pause_reason = ?2, updated_at = datetime('now') WHERE id = ?1",
        params![campaign_id, reason],
    )?;
    log_event(
        &tx,
        campaign_id,
        "campaign_paused",
        actor,
        &serde_json::json!({ "reason": reason }),
    )?;
    tx.commit()?;

    get_campaign_detail(conn, campaign_id)?
        .ok_or_else(|| AppError::General("paused campaign disappeared".into()))
}

pub fn stop_campaign(
    conn: &Connection,
    campaign_id: &str,
    actor: &str,
) -> Result<CampaignDetail, AppError> {
    let tx = write_lock(conn)?;
    let status: String = conn
        .query_row(
            "SELECT status FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;
    if status == "completed" {
        return Err(AppError::General(
            "campaign is already completed".into(),
        ));
    }
    tx.execute(
        "UPDATE campaigns
         SET status = 'stopped', needs_reapproval = 0, updated_at = datetime('now')
         WHERE id = ?1",
        params![campaign_id],
    )?;
    log_event(
        &tx,
        campaign_id,
        "campaign_stopped",
        actor,
        &serde_json::json!({}),
    )?;
    tx.commit()?;

    get_campaign_detail(conn, campaign_id)?
        .ok_or_else(|| AppError::General("stopped campaign disappeared".into()))
}

/// The surfaces that are a person acting in CXMail. Every other actor (`mcp`,
/// `agent`, anything new) gets the agent rules in [`delete_campaign`], so a
/// new caller fails safe.
fn is_human_actor(actor: &str) -> bool {
    matches!(actor, "desktop" | "remote")
}

/// Delete a campaign that never sent anything, with its steps, recipients,
/// approvals and events, in one immediate transaction (so the runner can't
/// claim a send between the check and the delete).
///
/// Rules, checked inside the transaction:
/// - **Everyone:** zero rows in `campaign_sends` (a campaign with any send
///   attempt keeps its history; stop it instead) and status is not `sending`.
/// - **Agents** (any actor but `desktop`/`remote`): additionally status is
///   `draft` or `stopped` and the campaign has no row in `campaign_approvals`,
///   so an agent can clean up drafts it made but never anything a person approved.
///
/// Returns the summary as it was just before the delete.
pub fn delete_campaign(
    conn: &Connection,
    campaign_id: &str,
    actor: &str,
) -> Result<CampaignSummary, AppError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let summary = get_campaign_summary(&tx, campaign_id)?
        .ok_or_else(|| AppError::General(format!("campaign '{campaign_id}' not found")))?;

    let sends: i64 = tx.query_row(
        "SELECT COUNT(*) FROM campaign_sends WHERE campaign_id = ?1",
        params![campaign_id],
        |r| r.get(0),
    )?;
    if sends > 0 {
        return Err(AppError::General(format!(
            "This campaign has already sent {sends} email{}; stop it instead so its history is kept.",
            if sends == 1 { "" } else { "s" }
        )));
    }
    if summary.status == "sending" {
        return Err(AppError::General(
            "This campaign is sending right now; pause or stop it before deleting it.".into(),
        ));
    }
    if !is_human_actor(actor) {
        if !matches!(summary.status.as_str(), "draft" | "stopped") {
            return Err(AppError::General(format!(
                "Agents can only delete draft or stopped campaigns, and this one is {}. Stop it instead, or ask the person to delete it in CXMail.",
                summary.status
            )));
        }
        let approvals: i64 = tx.query_row(
            "SELECT COUNT(*) FROM campaign_approvals WHERE campaign_id = ?1",
            params![campaign_id],
            |r| r.get(0),
        )?;
        if approvals > 0 {
            return Err(AppError::General(
                "A person approved this campaign, so only a person can delete it in CXMail. Stop it instead.".into(),
            ));
        }
    }

    // Children first, explicitly: the FKs cascade, but only on a connection
    // with `PRAGMA foreign_keys = ON`, and this must not depend on the caller.
    for table in ["campaign_edits", "campaign_email_checks"] {
        tx.execute(
            &format!(
                "DELETE FROM {table} WHERE recipient_id IN
                 (SELECT id FROM campaign_recipients WHERE campaign_id = ?1)"
            ),
            params![campaign_id],
        )?;
    }
    for table in [
        "campaign_events",
        "campaign_approvals",
        "campaign_sends",
        "campaign_recipients",
        "campaign_steps",
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE campaign_id = ?1"),
            params![campaign_id],
        )?;
    }
    tx.execute("DELETE FROM campaigns WHERE id = ?1", params![campaign_id])?;
    tx.commit()?;
    Ok(summary)
}

/// Pause any active campaign owned by an account whose `campaign_sender` flag was turned off.
pub(super) fn pause_campaigns_for_disabled_sender(
    tx: &rusqlite::Transaction<'_>,
    account_id: &str,
    actor: &str,
) -> Result<usize, AppError> {
    let mut stmt = tx.prepare(
        "SELECT id FROM campaigns
         WHERE account_id = ?1 AND status IN ('approved', 'sending')",
    )?;
    let ids: Vec<String> = stmt
        .query_map(params![account_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in &ids {
        tx.execute(
            "UPDATE campaigns
             SET status = 'paused', pause_reason = 'sender_disabled', updated_at = datetime('now')
             WHERE id = ?1",
            params![id],
        )?;
        log_event(
            tx,
            id,
            "campaign_paused",
            actor,
            &serde_json::json!({ "reason": "sender_disabled" }),
        )?;
    }
    Ok(ids.len())
}

// ─── Queries (List / Detail / Sidebar Summary) ───────────────────────────────

pub fn list_campaigns(
    conn: &Connection,
    status_filter: Option<&str>,
) -> Result<Vec<CampaignSummary>, AppError> {
    let sql = if status_filter.is_some() {
        "SELECT id FROM campaigns WHERE status = ?1 ORDER BY updated_at DESC, created_at DESC"
    } else {
        "SELECT id FROM campaigns ORDER BY updated_at DESC, created_at DESC"
    };
    let mut stmt = conn.prepare(sql)?;
    let ids: Vec<String> = if let Some(st) = status_filter {
        stmt.query_map(params![st], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    } else {
        stmt.query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    };

    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(summary) = get_campaign_summary(conn, &id)? {
            out.push(summary);
        }
    }
    Ok(out)
}

pub fn sidebar_summary(conn: &Connection) -> Result<CampaignSidebarSummary, AppError> {
    Ok(summarize(&list_campaigns(conn, None)?))
}

/// The sidebar badge counts, also for a list read from the Mac that runs them.
pub fn summarize(all: &[CampaignSummary]) -> CampaignSidebarSummary {
    let mut needs_approval = 0;
    let mut paused_stop_rule = 0;
    let mut sending = 0;
    for c in all {
        if c.needs_reapproval || c.edits_waiting > 0 || (c.status == "draft" && c.counts.eligible > 0) {
            needs_approval += 1;
        }
        if c.status == "paused"
            && matches!(
                c.pause_reason.as_deref(),
                Some(
                    "bounce_threshold"
                        | "unsubscribe_threshold"
                        | "fingerprint_mismatch"
                        | "approval_expired"
                )
            )
        {
            paused_stop_rule += 1;
        }
        if matches!(c.status.as_str(), "approved" | "sending") {
            sending += 1;
        }
    }
    CampaignSidebarSummary {
        needs_approval,
        paused_stop_rule,
        sending,
        total: all.len() as i32,
    }
}

pub fn get_campaign_summary(
    conn: &Connection,
    campaign_id: &str,
) -> Result<Option<CampaignSummary>, AppError> {
    let row: Option<(
        String,
        String,
        String,
        String,
        String,
        i32,
        i32,
        i32,
        String,
        i32,
        i32,
        i32,
        i32,
        Option<String>,
        Option<String>,
        String,
        String,
        String,
        Option<String>,
    )> = conn
        .query_row(
            "SELECT id, name, account_id, status, slots_json,
                    daily_cap, min_gap_seconds, max_gap_seconds,
                    window_days, window_start_hour, window_end_hour,
                    approval_ttl_days, needs_reapproval, reapproval_kind,
                    pause_reason, created_by, created_at, updated_at, start_date
             FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                    r.get(12)?,
                    r.get(13)?,
                    r.get(14)?,
                    r.get(15)?,
                    r.get(16)?,
                    r.get(17)?,
                    r.get(18)?,
                ))
            },
        )
        .optional()?;

    let Some((
        id,
        name,
        account_id,
        status,
        slots_json,
        daily_cap,
        min_gap_seconds,
        max_gap_seconds,
        window_days,
        window_start_hour,
        window_end_hour,
        approval_ttl_days,
        needs_reapproval_i,
        reapproval_kind,
        pause_reason,
        created_by,
        created_at,
        updated_at,
        start_date,
    )) = row
    else {
        return Ok(None);
    };

    let (sender_email, sender_is_campaign_account) = accounts::get_by_id(conn, &account_id)?
        .map(|a| (a.email, a.campaign_sender))
        .unwrap_or_else(|| (account_id.clone(), false));

    let slots: Vec<String> = serde_json::from_str(&slots_json).unwrap_or_default();
    let step_count: i32 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_steps WHERE campaign_id = ?1",
        params![id],
        |r| r.get(0),
    )?;

    let counts = load_campaign_counts(conn, &id, &account_id)?;
    let latest_approval = load_latest_approval(conn, &id)?;
    let next_send_at = if matches!(status.as_str(), "approved" | "sending") && needs_reapproval_i == 0
    {
        estimate_next_send_at(
            conn,
            &account_id,
            daily_cap,
            min_gap_seconds,
            &window_days,
            window_start_hour,
            window_end_hour,
            counts.sends_today_account,
            start_date.as_deref(),
        )?
    } else {
        None
    };
    let scheduled = matches!(status.as_str(), "approved" | "sending")
        && !start_date_reached(
            Local::now().fixed_offset(),
            start_date.as_deref().and_then(|d| parse_start_date(d).ok()),
        );
    let edits_waiting = edits::waiting_ids(conn, &id)?.len() as i32;
    let show_postal_address = shows_postal_address(conn, &id)?;

    Ok(Some(CampaignSummary {
        id,
        name,
        account_id,
        sender_email,
        sender_is_campaign_account,
        status,
        slots,
        daily_cap,
        min_gap_seconds,
        max_gap_seconds,
        window_days,
        window_start_hour,
        window_end_hour,
        approval_ttl_days,
        needs_reapproval: needs_reapproval_i != 0,
        reapproval_kind,
        pause_reason,
        created_by,
        created_at,
        updated_at,
        step_count,
        counts,
        next_send_at,
        latest_approval,
        start_date,
        scheduled,
        show_postal_address,
        edits_waiting,
    }))
}

pub fn get_campaign_detail(
    conn: &Connection,
    campaign_id: &str,
) -> Result<Option<CampaignDetail>, AppError> {
    // One snapshot: the fingerprints a screen approves with must belong to the words
    // and people it lists, even if an agent edits the draft while this reads.
    let _snapshot = if conn.is_autocommit() { Some(conn.unchecked_transaction()?) } else { None };
    let Some(mut summary) = get_campaign_summary(conn, campaign_id)? else {
        return Ok(None);
    };
    let steps = load_steps(conn, campaign_id)?;
    let recipients = load_recipients(conn, campaign_id)?;
    let events = load_events(conn, campaign_id, 200)?;
    let fp = compute_campaign_fingerprints(conn, campaign_id)?;
    let performance=studio::performance(conn,&summary,&recipients,&steps)?;
    let plan = studio::load(conn, campaign_id)?;
    let editing = edits::waiting_ids(conn, campaign_id)?;
    let edits = edits::waiting(
        conn, campaign_id, &steps, &summary.slots, &recipients, plan.as_ref(),
    )?;
    let email_check = email_check::summary(
        conn, &editing, &summary.slots, &steps, &recipients, plan.as_ref(), false,
    )?;
    if email_check.as_ref().is_some_and(|c| c.passed + c.allowed == 0)
        || (!editing.is_empty()
            && summary.counts.pending + summary.counts.active == editing.len() as i32)
    {
        summary.next_send_at = None; // nothing left may send
    }
    let terms_sha256 = terms_sha256(conn, &summary)?;
    Ok(Some(CampaignDetail {
        performance,
        email_check,
        edits,
        subjects: plan
            .map(|p| p.assignments.into_iter().map(|(rid, a)| (rid, a.subject)).collect())
            .unwrap_or_default(),
        summary,
        steps,
        recipients,
        events,
        steps_sha256: fp.steps_sha256,
        list_sha256: fp.list_sha256,
        terms_sha256,
    }))
}

// ─── Runner DB Primitives ─────────────────────────────────────────────────────

/// Move any `sending` row older than `stale_after_secs` to `unknown` so it is
/// surfaced accurately and NEVER retried.
pub fn reap_stale_sending_rows(
    conn: &mut Connection,
    stale_after_secs: i64,
) -> Result<Vec<StaleSend>, AppError> {
    let cutoff = (Utc::now() - Duration::seconds(stale_after_secs)).to_rfc3339();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut stmt = tx.prepare(
        "SELECT s.id, s.campaign_id, r.email, s.step_order
         FROM campaign_sends s
         JOIN campaign_recipients r ON r.id = s.recipient_id
         WHERE s.status = 'sending'
           AND COALESCE(s.claimed_at, s.created_at) <= ?1",
    )?;
    let stale: Vec<StaleSend> = stmt
        .query_map(params![cutoff], |r| {
            Ok(StaleSend {
                send_id: r.get(0)?,
                campaign_id: r.get(1)?,
                recipient_email: r.get(2)?,
                step_order: r.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    drop(stmt);

    for item in &stale {
        tx.execute(
            "UPDATE campaign_sends
             SET status = 'unknown',
                 error_message = 'interrupted mid-send; not retried',
                 updated_at = datetime('now')
             WHERE id = ?1 AND status = 'sending'",
            params![item.send_id],
        )?;
        log_event(
            &tx,
            &item.campaign_id,
            "send_unknown",
            "runner",
            &serde_json::json!({
                "send_id": item.send_id,
                "email": item.recipient_email,
                "step_order": item.step_order,
                "reason": "stale_sending_row",
            }),
        )?;
    }
    tx.commit()?;
    Ok(stale)
}

/// Atomically claim the next due send across all active campaigns.
///
/// Enforces every pre-send check inside one `BEGIN IMMEDIATE` transaction:
/// - account still `campaign_sender = 1`
/// - postal address set
/// - approval not expired (otherwise pauses with `approval_expired`)
/// - recomputed `steps_sha256` & `list_sha256` match latest approval (otherwise pauses `fingerprint_mismatch`)
/// - sending window in owner's local time
/// - per-account daily cap across ALL campaigns
/// - per-account jittered gap since last send across ALL campaigns
/// - no suggested edit to this person's email is waiting for a decision (`edits`)
/// - recipient still eligible, not suppressed, no prior `sending`/`unknown`/`failed` send
/// - if the owner uses the email check, these exact words passed it (`email_check`)
/// - step delay elapsed for follow-ups
/// - transitions `pending -> sending` before returning `ClaimedSend`
pub fn claim_next_send(
    conn: &mut Connection,
    now_utc: DateTime<Utc>,
    local_offset: FixedOffset,
) -> Result<(Option<ClaimedSend>, Vec<ClaimTickNotice>), AppError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut notices = Vec::new();

    let postal_opt = get_postal_address(&tx)?;
    let now_local = now_utc.with_timezone(&local_offset);
    let day_start_utc = local_day_start_utc(now_local).to_rfc3339();
    let now_iso = now_utc.to_rfc3339();

    let mut stmt = tx.prepare(
        "SELECT id, name, account_id, slots_json, daily_cap, min_gap_seconds, max_gap_seconds,
                window_days, window_start_hour, window_end_hour, start_date
         FROM campaigns
         WHERE status IN ('approved', 'sending') AND needs_reapproval = 0
         ORDER BY (SELECT count(*) FROM campaign_sends cs WHERE cs.campaign_id=campaigns.id
            AND cs.status='sent' AND COALESCE(cs.sent_at,cs.claimed_at,cs.created_at)>=?1),
            created_at ASC, rowid ASC",
    )?;
    let active_campaigns: Vec<(
        String,
        String,
        String,
        String,
        i32,
        i32,
        i32,
        String,
        i32,
        i32,
        Option<String>,
    )> = stmt
        .query_map([&day_start_utc], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    drop(stmt);

    let mut claimed: Option<ClaimedSend> = None;

    for (
        campaign_id,
        campaign_name,
        account_id,
        slots_json,
        daily_cap,
        min_gap_seconds,
        max_gap_seconds,
        window_days_str,
        window_start_hour,
        window_end_hour,
        start_date,
    ) in active_campaigns
    {
        // Planned start: nothing is claimed before the start date's local day.
        // An unparseable stored date fails closed (skip), never open.
        match start_date.as_deref().map(parse_start_date) {
            Some(Ok(date)) if !start_date_reached(now_local, Some(date)) => continue,
            Some(Err(_)) => continue,
            _ => {}
        }

        let Some(account) = accounts::get_by_id(&tx, &account_id)? else {
            continue;
        };
        if !account.campaign_sender {
            pause_in_tx(&tx, &campaign_id, "sender_disabled", "runner")?;
            notices.push(ClaimTickNotice {
                campaign_id,
                campaign_name,
                reason: "sender_disabled".into(),
            });
            continue;
        }
        let Some(ref postal_address) = postal_opt else {
            continue;
        };

        // Approval & expiry check.
        let Some(latest_approval) = load_latest_approval(&tx, &campaign_id)? else {
            pause_in_tx(&tx, &campaign_id, "needs_reapproval", "runner")?;
            continue;
        };
        let Some(expires_at) = parse_utc(&latest_approval.expires_at) else {
            pause_in_tx(&tx, &campaign_id, "approval_expired", "runner")?;
            continue;
        };
        if expires_at <= now_utc {
            pause_in_tx(&tx, &campaign_id, "approval_expired", "runner")?;
            notices.push(ClaimTickNotice {
                campaign_id,
                campaign_name,
                reason: "approval_expired".into(),
            });
            continue;
        }

        // Fingerprint recheck before EVERY send.
        let fp = compute_campaign_fingerprints(&tx, &campaign_id)?;
        if fp.steps_sha256 != latest_approval.steps_sha256
            || fp.list_sha256 != latest_approval.list_sha256
        {
            pause_in_tx(&tx, &campaign_id, "fingerprint_mismatch", "runner")?;
            notices.push(ClaimTickNotice {
                campaign_id,
                campaign_name,
                reason: "fingerprint_mismatch".into(),
            });
            continue;
        }

        // Sending window check.
        let window_days = match parse_window_days(&window_days_str) {
            Ok(d) => d,
            Err(_) => continue,
        };
        if !is_within_sending_window(now_local, &window_days, window_start_hour, window_end_hour) {
            continue;
        }

        // Per-account daily cap across ALL campaigns.
        let sends_today = account_sends_today(&tx, &account_id, &day_start_utc)?;
        let effective_cap = daily_cap.min(MAX_DAILY_CAP);
        if sends_today >= effective_cap {
            continue;
        }

        // Per-account jittered gap across ALL campaigns.
        if let Some((last_id, last_ts)) = account_last_send_at(&tx, &account_id)? {
            if let Some(last_dt) = parse_utc(&last_ts) {
                let required_gap =
                    jittered_gap_seconds(min_gap_seconds as i64, max_gap_seconds as i64, last_id as u64);
                let elapsed = (now_utc - last_dt).num_seconds();
                if elapsed < required_gap {
                    continue;
                }
            }
        }

        let steps = load_steps(&tx, &campaign_id)?;
        if steps.is_empty() {
            continue;
        }
        let total_steps = steps.len() as i32;
        let declared_slots: Vec<String> = serde_json::from_str(&slots_json).unwrap_or_default();

        let experiment=studio::load(&tx,&campaign_id)?;
        let recent=if experiment.is_some(){studio::recent(&tx,now_utc)?}else{HashMap::new()};
        let must_pass = email_check::required(&tx)?;
        // Find an eligible recipient with a due step.
        // The local sourcing job installs this opt-in view and an insert guard
        // in one transaction. Skip held recipients so they cannot starve later
        // verified recipients. Missing evidence (including a missing view) never
        // falls back to the unrestricted query on a managed database.
        let managed = get_setting(&tx, "require_verified_mailbox")?.is_some();
        let mut r_stmt = tx.prepare(if managed {
            "SELECT r.id, r.email, r.slots_json FROM campaign_recipients r
             JOIN cx_outreach_current v ON v.recipient_id=r.id AND v.email=r.email
             WHERE r.campaign_id=?1 AND r.status IN ('pending','active')
               AND r.approved_at IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM campaign_edits e WHERE e.recipient_id=r.id)
             ORDER BY r.id ASC"
        } else {
            "SELECT id, email, slots_json
             FROM campaign_recipients
             WHERE campaign_id = ?1 AND status IN ('pending', 'active') AND approved_at IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM campaign_edits e WHERE e.recipient_id=campaign_recipients.id)
             ORDER BY id ASC"
        })?;
        let candidates: Vec<(i64, String, String)> = r_stmt
            .query_map(params![campaign_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        drop(r_stmt);

        for (recipient_id, recipient_email, r_slots_json) in candidates {
            // Re-check suppression list right before claiming.
            if let Some(sup) = check_suppressed(&tx, &recipient_email)? {
                tx.execute(
                    "UPDATE campaign_recipients
                     SET status = 'excluded', exclude_reason = ?2, updated_at = datetime('now')
                     WHERE id = ?1",
                    params![recipient_id, sup.exclude_reason()],
                )?;
                log_event(
                    &tx,
                    &campaign_id,
                    "recipient_suppressed_pre_send",
                    "runner",
                    &serde_json::json!({
                        "email": recipient_email,
                        "reason": sup.exclude_reason(),
                    }),
                )?;
                continue;
            }

            // Inspect existing sends for this recipient.
            let mut s_stmt = tx.prepare(
                "SELECT step_order, status, rendered_subject, message_id, sent_at
                 FROM campaign_sends
                 WHERE campaign_id = ?1 AND recipient_id = ?2
                 ORDER BY step_order ASC",
            )?;
            let prev_sends: Vec<(i32, String, Option<String>, Option<String>, Option<String>)> =
                s_stmt
                    .query_map(params![campaign_id, recipient_id], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                    })?
                    .collect::<Result<_, _>>()?;
            drop(s_stmt);

            // Never send further steps if any step is in-flight, unknown, or failed.
            if prev_sends
                .iter()
                .any(|(_, st, _, _, _)| matches!(st.as_str(), "sending" | "unknown" | "failed"))
            {
                continue;
            }

            let max_sent_step = prev_sends
                .iter()
                .filter(|(_, st, _, _, _)| st == "sent")
                .map(|(ord, _, _, _, _)| *ord)
                .max()
                .unwrap_or(0);

            let next_step_order = max_sent_step + 1;
            if next_step_order > total_steps {
                tx.execute(
                    "UPDATE campaign_recipients SET status = 'done', updated_at = datetime('now') WHERE id = ?1",
                    params![recipient_id],
                )?;
                continue;
            }

            let Some(step) = steps.iter().find(|st| st.step_order == next_step_order) else {
                continue;
            };

            // Check delay since previous step.
            if next_step_order > 1 {
                let prev_sent_at = prev_sends
                    .iter()
                    .find(|(ord, st, _, _, _)| *ord == next_step_order - 1 && st == "sent")
                    .and_then(|(_, _, _, _, ts)| ts.as_deref())
                    .and_then(parse_utc);
                let Some(prev_dt) = prev_sent_at else {
                    continue;
                };
                let delay_secs = step
                    .delay_seconds_override
                    .unwrap_or_else(|| (step.delay_days as i64) * 86_400);
                if (now_utc - prev_dt).num_seconds() < delay_secs {
                    continue;
                }
            }

            // Render subject & body before claiming (fail cleanly if slot missing).
            let r_slots: BTreeMap<String, String> =
                serde_json::from_str(&r_slots_json).unwrap_or_default();
            if let Err(missing) = check_recipient_slots(&declared_slots, &r_slots) {
                tx.execute(
                    "UPDATE campaign_recipients
                     SET status = 'excluded', exclude_reason = ?2, updated_at = datetime('now')
                     WHERE id = ?1",
                    params![recipient_id, format!("missing_slot:{missing}")],
                )?;
                continue;
            }

            if let Some(arm)=experiment.as_ref().and_then(|p|p.assignments.get(&recipient_id)){
                if !studio::allowed(arm,&recipient_email,now_utc,&recent,&window_days,window_start_hour,window_end_hour){continue}
            }
            let step1_subject = prev_sends
                .iter()
                .find(|(ord, _, _, _, _)| *ord == 1)
                .and_then(|(_, _, subj, _, _)| subj.clone())
                .unwrap_or_default();
            // Held, or edited since its check: skip it, so it can't block the others.
            let mut check_sha256 = None;
            if must_pass {
                let Some(words) = email_check::email(
                    experiment.as_ref(),
                    &steps,
                    &declared_slots,
                    recipient_id,
                    &recipient_email,
                    &r_slots,
                    (next_step_order > 1).then(|| step1_subject.clone()),
                ) else {
                    continue;
                };
                if !email_check::cleared(&tx, recipient_id, &words.content_sha256)? {
                    continue;
                }
                check_sha256 = Some(words.content_sha256);
            }
            let canonical_step = studio::step(experiment.as_ref(), recipient_id,step.to_canonical());
            let rendered_subject = if next_step_order == 1 {
                match render_template(
                    canonical_step.subject_template.as_deref().unwrap_or(""),
                    &declared_slots,
                    &r_slots,
                ) {
                    Ok(v) => v,
                    Err(_) => continue,
                }
            } else {
                match render_step_subject(&canonical_step, &step1_subject, &declared_slots, &r_slots)
                {
                    Ok(v) => v,
                    Err(_) => continue,
                }
            };
            let rendered_body_raw =
                match render_template(&canonical_step.body_template, &declared_slots, &r_slots) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
            let (sender_display_name, sender_signature) = load_account_identity(&tx, &account)?;
            let sender_display_name=experiment.as_ref().map(|p|p.sender_name.clone()).or(sender_display_name);
            let printed_address =
                shows_postal_address(&tx, &campaign_id)?.then_some(postal_address.as_str());
            let rendered_body_plain = compose_campaign_plain_body(
                &rendered_body_raw,
                sender_signature.as_deref(),
                printed_address,
            );
            let rendered_body_html = compose_campaign_html_body(
                &rendered_body_raw,
                sender_signature.as_deref(),
                printed_address,
            );

            // Threading headers for follow-up steps.
            let references: Vec<String> = prev_sends
                .iter()
                .filter(|(_, st, _, _, _)| st == "sent")
                .filter_map(|(_, _, _, mid, _)| mid.clone())
                .collect();
            let in_reply_to = if next_step_order > 1 {
                references.last().cloned()
            } else {
                None
            };

            // Atomic claim: insert `campaign_sends` row in `sending` state!
            tx.execute(
                "INSERT INTO campaign_sends (
                    campaign_id, recipient_id, step_order, account_id,
                    status, rendered_subject, claimed_at, created_at, updated_at,
                    rendered_body_plain, check_sha256
                ) VALUES (?1, ?2, ?3, ?4, 'sending', ?5, ?6, ?6, ?6, ?7, ?8)",
                params![
                    campaign_id,
                    recipient_id,
                    next_step_order,
                    account_id,
                    rendered_subject,
                    now_iso,
                    rendered_body_plain,
                    check_sha256,
                ],
            )?;
            let send_id = tx.last_insert_rowid();

            tx.execute(
                "UPDATE campaigns SET status = 'sending', updated_at = datetime('now')
                 WHERE id = ?1 AND status = 'approved'",
                params![campaign_id],
            )?;
            tx.execute(
                "UPDATE campaign_recipients SET status = 'active', updated_at = datetime('now')
                 WHERE id = ?1 AND status = 'pending'",
                params![recipient_id],
            )?;

            claimed = Some(ClaimedSend {
                send_id,
                campaign_id: campaign_id.clone(),
                campaign_name: campaign_name.clone(),
                recipient_id,
                recipient_email,
                recipient_slots: r_slots,
                account_id: account_id.clone(),
                sender_email: account.email.clone(),
                sender_display_name,
                sender_signature,
                postal_address: postal_address.clone(),
                step_order: next_step_order,
                total_steps,
                rendered_subject,
                rendered_body_plain,
                rendered_body_html,
                list_unsubscribe: list_unsubscribe_header(&account.email),
                in_reply_to,
                references,
            });
            break;
        }

        // Check whether this campaign is now completely finished.
        if claimed.is_none() {
            if check_and_mark_completed_in_tx(&tx, &campaign_id)? {
                notices.push(ClaimTickNotice {
                    campaign_id,
                    campaign_name,
                    reason: "completed".into(),
                });
            }
        } else {
            break;
        }
    }

    tx.commit()?;
    Ok((claimed, notices))
}

/// Finalize a claimed send row after SMTP returns.
/// Returns `Some(campaign_name)` if this send completed the campaign.
pub fn complete_claimed_send(
    conn: &mut Connection,
    send_id: i64,
    outcome: SendOutcome,
) -> Result<Option<String>, AppError> {
    complete_claimed_send_at(conn, send_id, outcome, Utc::now())
}

pub fn complete_claimed_send_at(
    conn: &mut Connection,
    send_id: i64,
    outcome: SendOutcome,
    now_utc: DateTime<Utc>,
) -> Result<Option<String>, AppError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let row: Option<(String, i64, i32, String)> = tx
        .query_row(
            "SELECT s.campaign_id, s.recipient_id, s.step_order, r.email
             FROM campaign_sends s
             JOIN campaign_recipients r ON r.id = s.recipient_id
             WHERE s.id = ?1",
            params![send_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((campaign_id, recipient_id, step_order, email)) = row else {
        tx.commit()?;
        return Ok(None);
    };

    let now_iso = now_utc.to_rfc3339();
    match outcome {
        SendOutcome::Sent {
            message_id,
            rendered_subject,
        } => {
            tx.execute(
                "UPDATE campaign_sends
                 SET status = 'sent', message_id = ?2, rendered_subject = ?3,
                     sent_at = ?4, updated_at = ?4
                 WHERE id = ?1",
                params![send_id, message_id, rendered_subject, now_iso],
            )?;
            let total_steps: i32 = tx.query_row(
                "SELECT COUNT(*) FROM campaign_steps WHERE campaign_id = ?1",
                params![campaign_id],
                |r| r.get(0),
            )?;
            if step_order >= total_steps {
                tx.execute(
                    "UPDATE campaign_recipients
                     SET status = 'done', updated_at = datetime('now')
                     WHERE id = ?1 AND status IN ('pending', 'active')",
                    params![recipient_id],
                )?;
            }
            log_event(
                &tx,
                &campaign_id,
                "message_sent",
                "runner",
                &serde_json::json!({
                    "send_id": send_id,
                    "email": email,
                    "step_order": step_order,
                    "message_id": message_id,
                }),
            )?;
        }
        SendOutcome::FailedPreSend(err) => {
            tx.execute(
                "UPDATE campaign_sends
                 SET status = 'failed', error_message = ?2, updated_at = ?3
                 WHERE id = ?1",
                params![send_id, err, now_iso],
            )?;
            log_event(
                &tx,
                &campaign_id,
                "send_failed",
                "runner",
                &serde_json::json!({
                    "send_id": send_id,
                    "email": email,
                    "step_order": step_order,
                    "error": err,
                }),
            )?;
        }
        SendOutcome::Unknown(err) => {
            tx.execute(
                "UPDATE campaign_sends
                 SET status = 'unknown', error_message = ?2, updated_at = ?3
                 WHERE id = ?1",
                params![send_id, err, now_iso],
            )?;
            log_event(
                &tx,
                &campaign_id,
                "send_unknown",
                "runner",
                &serde_json::json!({
                    "send_id": send_id,
                    "email": email,
                    "step_order": step_order,
                    "error": err,
                }),
            )?;
        }
    }

    let completed_name = if check_and_mark_completed_in_tx(&tx, &campaign_id)? {
        tx.query_row(
            "SELECT name FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    } else {
        None
    };

    tx.commit()?;
    Ok(completed_name)
}

// ─── Stop-Rule State Mutations ────────────────────────────────────────────────

pub fn mark_recipient_replied(
    conn: &Connection,
    campaign_id: &str,
    recipient_id: i64,
    reply_account_id: &str,
    reply_folder_name: &str,
    reply_message_uid: u32,
    reply_thread_root_id: Option<&str>,
) -> Result<bool, AppError> {
    let changed = conn.execute(
        "UPDATE campaign_recipients
         SET status = 'replied',
             reply_account_id = ?2,
             reply_folder_name = ?3,
             reply_message_uid = ?4,
             reply_thread_root_id = ?5,
             updated_at = datetime('now')
         WHERE id = ?1 AND status IN ('pending', 'active', 'done')",
        params![
            recipient_id,
            reply_account_id,
            reply_folder_name,
            reply_message_uid as i64,
            reply_thread_root_id,
        ],
    )?;
    if changed > 0 {
        let email: String = conn
            .query_row(
                "SELECT email FROM campaign_recipients WHERE id = ?1",
                params![recipient_id],
                |r| r.get(0),
            )
            .unwrap_or_default();
        log_event(
            conn,
            campaign_id,
            "recipient_replied",
            "runner",
            &serde_json::json!({
                "email": email,
                "account_id": reply_account_id,
                "folder": reply_folder_name,
                "uid": reply_message_uid,
                "thread_root_id": reply_thread_root_id,
            }),
        )?;
    }
    Ok(changed > 0)
}

pub fn mark_recipient_unsubscribed(
    conn: &Connection,
    campaign_id: &str,
    recipient_id: i64,
    email: &str,
    reply_account_id: &str,
    reply_folder_name: &str,
    reply_message_uid: u32,
    reply_thread_root_id: Option<&str>,
) -> Result<bool, AppError> {
    let changed = conn.execute(
        "UPDATE campaign_recipients
         SET status = 'unsubscribed',
             reply_account_id = ?2,
             reply_folder_name = ?3,
             reply_message_uid = ?4,
             reply_thread_root_id = ?5,
             updated_at = datetime('now')
         WHERE id = ?1 AND status IN ('pending', 'active', 'replied', 'done')",
        params![
            recipient_id,
            reply_account_id,
            reply_folder_name,
            reply_message_uid as i64,
            reply_thread_root_id,
        ],
    )?;
    let _ = add_suppression(
        conn,
        email,
        "unsubscribe",
        Some(&format!("Unsubscribe reply in campaign {campaign_id}")),
    )?;
    if changed > 0 {
        log_event(
            conn,
            campaign_id,
            "recipient_unsubscribed",
            "runner",
            &serde_json::json!({
                "email": email,
                "uid": reply_message_uid,
            }),
        )?;
    }
    Ok(changed > 0)
}

pub fn mark_recipient_bounced(
    conn: &Connection,
    campaign_id: &str,
    recipient_id: i64,
    email: &str,
    hard_bounce: bool,
    detail: &str,
) -> Result<bool, AppError> {
    let changed = conn.execute(
        "UPDATE campaign_recipients
         SET status = 'bounced', updated_at = datetime('now')
         WHERE id = ?1 AND status IN ('pending', 'active', 'done')",
        params![recipient_id],
    )?;
    if hard_bounce {
        let _ = add_suppression(
            conn,
            email,
            "bounce",
            Some(&format!("Hard bounce in campaign {campaign_id}: {detail}")),
        )?;
    }
    if changed > 0 {
        log_event(
            conn,
            campaign_id,
            "recipient_bounced",
            "runner",
            &serde_json::json!({
                "email": email,
                "hard_bounce": hard_bounce,
                "detail": detail,
            }),
        )?;
    }
    Ok(changed > 0)
}

/// Evaluate bounce/unsubscribe stop-rule rate thresholds for an active campaign.
/// Pauses the campaign and returns `Some((campaign_name, reason))` if tripped.
pub fn check_and_apply_rate_stop_rules(
    conn: &Connection,
    campaign_id: &str,
) -> Result<Option<(String, String)>, AppError> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT name, status FROM campaigns WHERE id = ?1",
            params![campaign_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((name, status)) = row else {
        return Ok(None);
    };
    if !matches!(status.as_str(), "approved" | "sending") {
        return Ok(None);
    }

    let total_sends: i64 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_sends WHERE campaign_id = ?1 AND status = 'sent'",
        params![campaign_id],
        |r| r.get(0),
    )?;
    let bounces: i64 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_recipients WHERE campaign_id = ?1 AND status = 'bounced'",
        params![campaign_id],
        |r| r.get(0),
    )?;
    let unsubs: i64 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_recipients WHERE campaign_id = ?1 AND status = 'unsubscribed'",
        params![campaign_id],
        |r| r.get(0),
    )?;

    // Count consecutive bounces from the most recent sent messages backwards.
    let mut stmt = conn.prepare(
        "SELECT r.status
         FROM campaign_sends s
         JOIN campaign_recipients r ON r.id = s.recipient_id
         WHERE s.campaign_id = ?1 AND s.status = 'sent'
         ORDER BY s.sent_at DESC, s.id DESC
         LIMIT 10",
    )?;
    let recent_statuses: Vec<String> = stmt
        .query_map(params![campaign_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let consecutive_bounces = recent_statuses
        .iter()
        .take_while(|st| st.as_str() == "bounced")
        .count();

    if let Some(reason) = evaluate_rate_thresholds(
        total_sends as usize,
        bounces as usize,
        consecutive_bounces,
        unsubs as usize,
    ) {
        pause_in_tx(conn, campaign_id, reason, "runner")?;
        return Ok(Some((name, reason.to_string())));
    }
    Ok(None)
}

/// Daily digest numbers for the owner's notification (sent today, replies, bounces).
#[derive(Debug, Clone, Default)]
pub struct DailyDigestStats {
    pub sent_today: i64,
    pub replies_today: i64,
    pub bounces_today: i64,
    pub unsubscribes_today: i64,
}

pub fn daily_digest_stats(
    conn: &Connection,
    day_start_utc_iso: &str,
) -> Result<DailyDigestStats, AppError> {
    let sent_today: i64 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_sends WHERE status = 'sent' AND sent_at >= ?1",
        params![day_start_utc_iso],
        |r| r.get(0),
    )?;
    let replies_today: i64 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_events WHERE event_type = 'recipient_replied' AND created_at >= ?1",
        params![day_start_utc_iso],
        |r| r.get(0),
    )?;
    let bounces_today: i64 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_events WHERE event_type = 'recipient_bounced' AND created_at >= ?1",
        params![day_start_utc_iso],
        |r| r.get(0),
    )?;
    let unsubscribes_today: i64 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_events WHERE event_type = 'recipient_unsubscribed' AND created_at >= ?1",
        params![day_start_utc_iso],
        |r| r.get(0),
    )?;
    Ok(DailyDigestStats {
        sent_today,
        replies_today,
        bounces_today,
        unsubscribes_today,
    })
}

// ─── Internal Helpers ─────────────────────────────────────────────────────────

pub fn resolve_account_by_id_or_email(
    conn: &Connection,
    id_or_email: &str,
) -> Result<accounts::Account, AppError> {
    let trimmed = id_or_email.trim();
    if let Some(a) = accounts::get_by_id(conn, trimmed)? {
        return Ok(a);
    }
    let norm = normalize_email(trimmed);
    for a in accounts::list(conn)? {
        if a.email.eq_ignore_ascii_case(&norm) {
            return Ok(a);
        }
    }
    Err(AppError::General(format!(
        "account '{id_or_email}' not found"
    )))
}

fn load_account_identity(
    conn: &Connection,
    account: &accounts::Account,
) -> Result<(Option<String>, Option<String>), AppError> {
    let idents = identities::list_by_account(conn, &account.id).unwrap_or_default();
    let matching = idents
        .iter()
        .find(|i| i.email.eq_ignore_ascii_case(&account.email))
        .or_else(|| idents.first());
    let display_name = matching
        .and_then(|i| i.display_name.clone())
        .or_else(|| account.display_name.clone());
    let send_as = identities::send_as_addresses(
        conn,
        &account.id,
        &account.email,
        account.display_name.as_deref(),
    )
    .ok()
    .and_then(|list| list.into_iter().find(|a| a.is_primary));
    let signature = match send_as {
        Some(ref primary) => crate::db::signatures::resolve(
            conn,
            &account.id,
            primary,
            crate::db::signatures::SignatureContext::New,
            crate::db::signatures::SignatureSelection::Auto,
        )
        .ok()
        .flatten()
        .map(|s| s.html),
        None => matching.and_then(|i| i.signature_html.clone()),
    };
    Ok((display_name, signature))
}

fn load_steps(conn: &Connection, campaign_id: &str) -> Result<Vec<CampaignStep>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, campaign_id, step_order, subject_template, body_template, delay_days, delay_seconds_override
         FROM campaign_steps WHERE campaign_id = ?1 ORDER BY step_order ASC",
    )?;
    let rows = stmt.query_map(params![campaign_id], |r| {
        Ok(CampaignStep {
            id: r.get(0)?,
            campaign_id: r.get(1)?,
            step_order: r.get(2)?,
            subject_template: r.get(3)?,
            body_template: r.get(4)?,
            delay_days: r.get(5)?,
            delay_seconds_override: r.get(6)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(AppError::Database)
}

fn load_recipients(
    conn: &Connection,
    campaign_id: &str,
) -> Result<Vec<CampaignRecipient>, AppError> {
    let mut send_stats: HashMap<i64, (i32, Option<String>)> = HashMap::new();
    {
        let mut s_stmt = conn.prepare(
            "SELECT recipient_id, COUNT(*), MAX(sent_at)
             FROM campaign_sends
             WHERE campaign_id = ?1 AND status = 'sent'
             GROUP BY recipient_id",
        )?;
        let rows = s_stmt.query_map(params![campaign_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i32>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        for r in rows {
            let (rid, cnt, last) = r?;
            send_stats.insert(rid, (cnt, last));
        }
    }

    let mut stmt = conn.prepare(
        "SELECT id, campaign_id, email, slots_json, status, exclude_reason, approved_at,
                reply_account_id, reply_folder_name, reply_message_uid, reply_thread_root_id,
                created_at
         FROM campaign_recipients
         WHERE campaign_id = ?1
         ORDER BY id ASC",
    )?;
    let rows = stmt.query_map(params![campaign_id], |r| {
        let id: i64 = r.get(0)?;
        let slots_json: String = r.get(3)?;
        let slots: BTreeMap<String, String> = serde_json::from_str(&slots_json).unwrap_or_default();
        let (steps_sent, last_sent_at) = send_stats.get(&id).cloned().unwrap_or((0, None));
        let reply_uid: Option<i64> = r.get(9)?;
        Ok(CampaignRecipient {
            id,
            campaign_id: r.get(1)?,
            email: r.get(2)?,
            slots,
            status: r.get(4)?,
            exclude_reason: r.get(5)?,
            approved_at: r.get(6)?,
            steps_sent,
            last_sent_at,
            reply_account_id: r.get(7)?,
            reply_folder_name: r.get(8)?,
            reply_message_uid: reply_uid.map(|u| u as u32),
            reply_thread_root_id: r.get(10)?,
            created_at: r.get(11)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(AppError::Database)
}

fn load_events(
    conn: &Connection,
    campaign_id: &str,
    limit: i64,
) -> Result<Vec<CampaignEvent>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, campaign_id, event_type, actor, detail_json, created_at
         FROM campaign_events
         WHERE campaign_id = ?1
         ORDER BY id DESC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![campaign_id, limit], |r| {
        let detail_str: String = r.get(4)?;
        let detail: serde_json::Value =
            serde_json::from_str(&detail_str).unwrap_or_else(|_| serde_json::json!({}));
        Ok(CampaignEvent {
            id: r.get(0)?,
            campaign_id: r.get(1)?,
            event_type: r.get(2)?,
            actor: r.get(3)?,
            detail,
            created_at: r.get(5)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(AppError::Database)
}

pub fn load_latest_approval(
    conn: &Connection,
    campaign_id: &str,
) -> Result<Option<CampaignApproval>, AppError> {
    conn.query_row(
        "SELECT id, campaign_id, steps_sha256, list_sha256, account_id,
                daily_cap, min_gap_seconds, max_gap_seconds,
                window_days, window_start_hour, window_end_hour,
                expires_at, approver_surface, approval_kind, recipient_count, created_at,
                start_date
         FROM campaign_approvals
         WHERE campaign_id = ?1
         ORDER BY id DESC
         LIMIT 1",
        params![campaign_id],
        map_approval,
    )
    .optional()
    .map_err(AppError::Database)
}

fn map_approval(row: &rusqlite::Row<'_>) -> rusqlite::Result<CampaignApproval> {
    Ok(CampaignApproval {
        id: row.get(0)?,
        campaign_id: row.get(1)?,
        steps_sha256: row.get(2)?,
        list_sha256: row.get(3)?,
        account_id: row.get(4)?,
        daily_cap: row.get(5)?,
        min_gap_seconds: row.get(6)?,
        max_gap_seconds: row.get(7)?,
        window_days: row.get(8)?,
        window_start_hour: row.get(9)?,
        window_end_hour: row.get(10)?,
        expires_at: row.get(11)?,
        approver_surface: row.get(12)?,
        approval_kind: row.get(13)?,
        recipient_count: row.get(14)?,
        created_at: row.get(15)?,
        start_date: row.get(16)?,
    })
}

fn load_campaign_counts(
    conn: &Connection,
    campaign_id: &str,
    account_id: &str,
) -> Result<CampaignCounts, AppError> {
    let mut c = CampaignCounts {
        total_recipients: 0,
        eligible: 0,
        pending: 0,
        active: 0,
        done: 0,
        replied: 0,
        bounced: 0,
        unsubscribed: 0,
        excluded: 0,
        sends_sent: 0,
        sends_unknown: 0,
        sends_failed: 0,
        sends_today_campaign: 0,
        sends_today_account: 0,
        delta_new_recipients: 0,
        sends_total: 0,
    };

    let mut stmt = conn.prepare(
        "SELECT status, COUNT(*), SUM(CASE WHEN approved_at IS NULL THEN 1 ELSE 0 END)
         FROM campaign_recipients
         WHERE campaign_id = ?1
         GROUP BY status",
    )?;
    let rows = stmt.query_map(params![campaign_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i32>(1)?,
            r.get::<_, i32>(2)?,
        ))
    })?;
    for r in rows {
        let (st, cnt, unapproved) = r?;
        c.total_recipients += cnt;
        if st != "excluded" {
            c.eligible += cnt;
            c.delta_new_recipients += unapproved;
        }
        match st.as_str() {
            "pending" => c.pending += cnt,
            "active" => c.active += cnt,
            "done" => c.done += cnt,
            "replied" => c.replied += cnt,
            "bounced" => c.bounced += cnt,
            "unsubscribed" => c.unsubscribed += cnt,
            "excluded" => c.excluded += cnt,
            _ => {}
        }
    }

    let mut s_stmt = conn.prepare(
        "SELECT status, COUNT(*) FROM campaign_sends WHERE campaign_id = ?1 GROUP BY status",
    )?;
    let s_rows = s_stmt.query_map(params![campaign_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?))
    })?;
    for r in s_rows {
        let (st, cnt) = r?;
        c.sends_total += cnt;
        match st.as_str() {
            "sent" => c.sends_sent += cnt,
            "unknown" => c.sends_unknown += cnt,
            "failed" => c.sends_failed += cnt,
            _ => {}
        }
    }

    let now_local = Local::now().fixed_offset();
    let day_start = local_day_start_utc(now_local).to_rfc3339();
    c.sends_today_campaign = conn.query_row(
        "SELECT COUNT(*) FROM campaign_sends
         WHERE campaign_id = ?1 AND status IN ('sending', 'sent', 'unknown')
           AND COALESCE(sent_at, claimed_at, created_at) >= ?2",
        params![campaign_id, day_start],
        |r| r.get(0),
    )?;
    c.sends_today_account = account_sends_today(conn, account_id, &day_start)?;

    Ok(c)
}

pub fn account_sends_today(
    conn: &Connection,
    account_id: &str,
    day_start_utc_iso: &str,
) -> Result<i32, AppError> {
    conn.query_row(
        "SELECT COUNT(*) FROM campaign_sends
         WHERE account_id = ?1 AND status IN ('sending', 'sent', 'unknown')
           AND COALESCE(sent_at, claimed_at, created_at) >= ?2",
        params![account_id, day_start_utc_iso],
        |r| r.get(0),
    )
    .map_err(AppError::Database)
}

pub fn account_last_send_at(
    conn: &Connection,
    account_id: &str,
) -> Result<Option<(i64, String)>, AppError> {
    conn.query_row(
        "SELECT id, COALESCE(sent_at, claimed_at, created_at)
         FROM campaign_sends
         WHERE account_id = ?1 AND status IN ('sending', 'sent', 'unknown')
         ORDER BY COALESCE(sent_at, claimed_at, created_at) DESC, id DESC
         LIMIT 1",
        params![account_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(AppError::Database)
}

fn estimate_next_send_at(
    conn: &Connection,
    account_id: &str,
    daily_cap: i32,
    min_gap_seconds: i32,
    window_days_str: &str,
    window_start_hour: i32,
    window_end_hour: i32,
    sends_today_account: i32,
    start_date: Option<&str>,
) -> Result<Option<String>, AppError> {
    let Ok(window_days) = parse_window_days(window_days_str) else {
        return Ok(None);
    };
    let now_local = Local::now().fixed_offset();
    let mut earliest = now_local;

    // A future start date is the floor: nothing sends before its window opens.
    if let Some(start) = start_date.and_then(|d| parse_start_date(d).ok()) {
        if !start_date_reached(now_local, Some(start)) {
            let opens = start_opens_utc(start, window_start_hour).with_timezone(now_local.offset());
            return Ok(next_window_open(opens, &window_days, window_start_hour, window_end_hour)
                .map(|dt| dt.to_rfc3339()));
        }
    }

    if sends_today_account >= daily_cap.min(MAX_DAILY_CAP) {
        // Next calendar day at window_start_hour.
        let tomorrow = (now_local.date_naive() + Duration::days(1))
            .and_hms_opt(window_start_hour as u32, 0, 0);
        if let Some(naive) = tomorrow {
            earliest = DateTime::<FixedOffset>::from_naive_utc_and_offset(
                naive - Duration::seconds(now_local.offset().local_minus_utc() as i64),
                *now_local.offset(),
            );
        }
    } else if let Some((_, last_ts)) = account_last_send_at(conn, account_id)? {
        if let Some(last_dt) = parse_utc(&last_ts) {
            let gap_ready = (last_dt + Duration::seconds(min_gap_seconds as i64))
                .with_timezone(now_local.offset());
            if gap_ready > earliest {
                earliest = gap_ready;
            }
        }
    }

    Ok(next_window_open(earliest, &window_days, window_start_hour, window_end_hour)
        .map(|dt| dt.to_rfc3339()))
}

fn load_previously_emailed_set(
    conn: &Connection,
    account_id: &str,
) -> Result<HashSet<String>, AppError> {
    let mut set = HashSet::new();

    // 1. Prior campaign sends from this account (sent/sending/unknown).
    if let Ok(mut stmt) = conn.prepare(
        "SELECT DISTINCT r.email
         FROM campaign_sends s
         JOIN campaign_recipients r ON r.id = s.recipient_id
         WHERE s.account_id = ?1 AND s.status IN ('sending', 'sent', 'unknown')",
    ) {
        if let Ok(rows) = stmt.query_map(params![account_id], |r| r.get::<_, String>(0)) {
            for email in rows.flatten() {
                set.insert(normalize_email(&email));
            }
        }
    }

    // 2. Sent folder messages in `messages` for this account.
    // Query gracefully if `messages` / `folders` tables don't exist in minimal unit-test DBs.
    let has_messages: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='messages')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if !has_messages {
        return Ok(set);
    }

    let mut sent_folders: Vec<String> = Vec::new();
    let has_folders: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='folders')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if has_folders {
        if let Ok(mut f_stmt) = conn.prepare(
            "SELECT name FROM folders WHERE account_id = ?1 AND (folder_type = 'sent' OR lower(name) LIKE '%sent%')",
        ) {
            if let Ok(rows) = f_stmt.query_map(params![account_id], |r| r.get::<_, String>(0)) {
                sent_folders.extend(rows.flatten());
            }
        }
    }

    if !sent_folders.is_empty() {
        for folder in &sent_folders {
            if let Ok(mut m_stmt) = conn.prepare(
                "SELECT to_list FROM messages
                 WHERE account_id = ?1 AND folder_name = ?2 AND to_list IS NOT NULL AND to_list != ''",
            ) {
                if let Ok(rows) =
                    m_stmt.query_map(params![account_id, folder], |r| r.get::<_, String>(0))
                {
                    for to_list in rows.flatten() {
                        collect_emails_from_to_list(&to_list, &mut set);
                    }
                }
            }
        }
    } else if let Ok(mut m_stmt) = conn.prepare(
        "SELECT to_list FROM messages
         WHERE account_id = ?1 AND lower(folder_name) LIKE '%sent%'
           AND to_list IS NOT NULL AND to_list != ''",
    ) {
        if let Ok(rows) = m_stmt.query_map(params![account_id], |r| r.get::<_, String>(0)) {
            for to_list in rows.flatten() {
                collect_emails_from_to_list(&to_list, &mut set);
            }
        }
    }

    Ok(set)
}

fn collect_emails_from_to_list(to_list: &str, out: &mut HashSet<String>) {
    // `to_list` is normally JSON `[{"name":"...","email":"a@b.com"}]` or a plain comma-separated list.
    if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(to_list) {
        for item in arr {
            if let Some(email) = item.get("email").and_then(|v| v.as_str()) {
                out.insert(normalize_email(email));
            } else if let Some(s) = item.as_str() {
                out.insert(normalize_email(s));
            }
        }
        return;
    }
    for part in to_list.split(',') {
        let p = part.trim();
        let addr = if let (Some(lt), Some(gt)) = (p.find('<'), p.find('>')) {
            if lt < gt {
                &p[lt + 1..gt]
            } else {
                p
            }
        } else {
            p
        };
        let norm = normalize_email(addr);
        if norm.contains('@') {
            out.insert(norm);
        }
    }
}

fn pause_in_tx(
    conn: &Connection,
    campaign_id: &str,
    reason: &str,
    actor: &str,
) -> Result<(), AppError> {
    conn.execute(
        "UPDATE campaigns
         SET status = 'paused', pause_reason = ?2, updated_at = datetime('now')
         WHERE id = ?1",
        params![campaign_id, reason],
    )?;
    log_event(
        conn,
        campaign_id,
        "campaign_paused",
        actor,
        &serde_json::json!({ "reason": reason }),
    )?;
    Ok(())
}

fn check_and_mark_completed_in_tx(conn: &Connection, campaign_id: &str) -> Result<bool, AppError> {
    let status: String = conn.query_row(
        "SELECT status FROM campaigns WHERE id = ?1",
        params![campaign_id],
        |r| r.get(0),
    )?;
    if !matches!(status.as_str(), "approved" | "sending") {
        return Ok(false);
    }
    let remaining: i64 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_recipients
         WHERE campaign_id = ?1 AND status IN ('pending', 'active')",
        params![campaign_id],
        |r| r.get(0),
    )?;
    let in_flight: i64 = conn.query_row(
        "SELECT COUNT(*) FROM campaign_sends
         WHERE campaign_id = ?1 AND status = 'sending'",
        params![campaign_id],
        |r| r.get(0),
    )?;
    if remaining == 0 && in_flight == 0 {
        conn.execute(
            "UPDATE campaigns SET status = 'completed', updated_at = datetime('now') WHERE id = ?1",
            params![campaign_id],
        )?;
        log_event(
            conn,
            campaign_id,
            "campaign_completed",
            "runner",
            &serde_json::json!({}),
        )?;
        return Ok(true);
    }
    Ok(false)
}

pub fn log_event(
    conn: &Connection,
    campaign_id: &str,
    event_type: &str,
    actor: &str,
    detail: &serde_json::Value,
) -> Result<(), AppError> {
    let detail_json =
        serde_json::to_string(detail).map_err(|e| AppError::General(e.to_string()))?;
    conn.execute(
        "INSERT INTO campaign_events (campaign_id, event_type, actor, detail_json)
         VALUES (?1, ?2, ?3, ?4)",
        params![campaign_id, event_type, actor, detail_json],
    )?;
    Ok(())
}

pub fn local_day_start_utc(local_dt: DateTime<FixedOffset>) -> DateTime<Utc> {
    let midnight_naive = local_dt
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .expect("00:00:00 is always valid");
    let utc_naive = midnight_naive - Duration::seconds(local_dt.offset().local_minus_utc() as i64);
    Utc.from_utc_datetime(&utc_naive)
}

pub fn parse_utc(raw: &str) -> Option<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S") {
        return Some(Utc.from_utc_datetime(&naive));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema;

    pub(super) fn setup_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        schema::initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts (id, email, display_name, provider, imap_host, smtp_host, campaign_sender)
             VALUES ('acc1', 'outreach@try.northwind.example', 'Sam', 'gmail', 'imap.gmail.com', 'smtp.gmail.com', 1),
                    ('acc2', 'primary@northwind.example', 'Sam', 'gmail', 'imap.gmail.com', 'smtp.gmail.com', 0)",
            [],
        )
        .unwrap();
        set_postal_address(&conn, "123 Main St, Austin, TX 78701").unwrap();
        conn
    }

    pub(super) fn sample_create(account_id: &str) -> CreateCampaignInput {
        CreateCampaignInput {
            name: "Q4 Pilot".into(),
            account_id: account_id.into(),
            slots: vec!["first_name".into(), "company".into()],
            steps: vec![
                StepInput {
                    step_order: 1,
                    subject_template: Some("Quick question for {{company}}".into()),
                    body_template: "Hi {{first_name}}, saw {{company}} growing.".into(),
                    delay_days: 0,
                    delay_seconds_override: None,
                },
                StepInput {
                    step_order: 2,
                    subject_template: None,
                    body_template: "Following up, {{first_name}}.".into(),
                    delay_days: 3,
                    delay_seconds_override: None,
                },
            ],
            daily_cap: Some(30),
            min_gap_seconds: Some(90),
            max_gap_seconds: Some(180),
            window_days: Some("1,2,3,4,5".into()),
            window_start_hour: Some(8),
            window_end_hour: Some(18),
            approval_ttl_days: Some(14),
            start_date: None,
        }
    }

    pub(super) fn rec(email: &str, first: &str, company: &str) -> RecipientInput {
        let mut slots = BTreeMap::new();
        if !first.is_empty() {
            slots.insert("first_name".into(), first.into());
        }
        if !company.is_empty() {
            slots.insert("company".into(), company.into());
        }
        RecipientInput {
            email: email.into(),
            slots,
        }
    }

    #[test]
    fn campaign_sender_changes_enforce_policy_pause_and_audit() {
        use accounts::{CampaignSenderAccount::Id, CampaignSenderActor::*};

        let conn = setup_db();
        for (id, email) in [
            ("gmail", "test@GMAIL.COM"),
            ("primary", "test@cxventures.io"),
        ] {
            conn.execute(
                "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
                 VALUES (?1, ?2, 'gmail', 'imap.example', 'smtp.example')",
                params![id, email],
            )
            .unwrap();
        }

        for (id, reason) in [
            ("gmail", "consumer email domain"),
            ("primary", "protected primary domain"),
        ] {
            let error = accounts::set_campaign_sender(&conn, Id(id), true, Mcp)
                .unwrap_err()
                .to_string();
            assert!(error.contains(reason), "{error}");
            assert!(error.contains("desktop app"), "{error}");
            assert!(
                !accounts::get_by_id(&conn, id)
                    .unwrap()
                    .unwrap()
                    .campaign_sender
            );
        }

        accounts::set_campaign_sender(&conn, Id("gmail"), true, Desktop).unwrap();
        accounts::set_campaign_sender(&conn, Id("primary"), true, Remote).unwrap();
        accounts::set_campaign_sender(&conn, Id("primary"), false, Mcp).unwrap();
        let sending = create_campaign(&conn, sample_create("gmail"), "desktop")
            .unwrap()
            .summary;
        let approved = create_campaign(&conn, sample_create("gmail"), "desktop")
            .unwrap()
            .summary;
        for (id, status) in [(&sending.id, "sending"), (&approved.id, "approved")] {
            conn.execute(
                "UPDATE campaigns SET status = ?1 WHERE id = ?2",
                params![status, id],
            )
            .unwrap();
        }

        let change = accounts::set_campaign_sender(&conn, Id("gmail"), false, Mcp).unwrap();
        assert_eq!(change.paused_campaigns, 2);
        assert!(!change.campaign_sender);
        assert_eq!(
            accounts::set_campaign_sender(&conn, Id("gmail"), false, Mcp)
                .unwrap()
                .paused_campaigns,
            0
        );

        for campaign in [sending, approved] {
            let detail = get_campaign_detail(&conn, &campaign.id).unwrap().unwrap();
            assert_eq!(detail.summary.status, "paused");
            assert_eq!(
                detail.summary.pause_reason.as_deref(),
                Some("sender_disabled")
            );
        }

        let audit = conn
            .prepare(
                "SELECT account_id, actor, old_enabled, new_enabled FROM campaign_sender_audit
             WHERE changed_at IS NOT NULL ORDER BY id",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let audit: Vec<_> = audit
            .iter()
            .map(|(id, actor, old, new)| (id.as_str(), actor.as_str(), *old, *new))
            .collect();
        assert_eq!(
            audit,
            [
                ("gmail", "desktop", false, true),
                ("primary", "remote", false, true),
                ("primary", "mcp", true, false),
                ("gmail", "mcp", true, false),
            ]
        );
    }

    #[test]
    fn non_campaign_account_cannot_create_campaign() {
        let conn = setup_db();
        let err = create_campaign(&conn, sample_create("acc2"), "agent").unwrap_err();
        assert!(err.to_string().contains("not enabled as a campaign sender"));
    }

    #[test]
    fn approval_refuses_missing_postal_address_and_mismatched_fingerprint() {
        let mut conn = setup_db();
        let c = create_campaign(&conn, sample_create("acc1"), "agent").unwrap();
        add_recipients(
            &conn,
            &c.summary.id,
            &[rec("alex@acme.example", "Alex", "Acme")],
            "agent",
        )
        .unwrap();
        let fp = compute_campaign_fingerprints(&conn, &c.summary.id).unwrap();

        // Remove postal address -> blocked.
        set_postal_address(&conn, "").unwrap();
        let err = approve_campaign(&mut conn, &c.summary.id, &fp.steps_sha256, &fp.list_sha256, "desktop")
            .unwrap_err();
        assert!(err.to_string().contains("postal address"));

        // Restore postal address, pass wrong list hash -> refused.
        set_postal_address(&conn, "123 Main St, Austin, TX").unwrap();
        let err = approve_campaign(&mut conn, &c.summary.id, &fp.steps_sha256, "deadbeef", "desktop")
            .unwrap_err();
        assert!(err.to_string().contains("fingerprint_mismatch"));

        // Matching fingerprints succeed.
        let appr = approve_campaign(&mut conn, &c.summary.id, &fp.steps_sha256, &fp.list_sha256, "desktop")
            .unwrap();
        assert_eq!(appr.steps_sha256, fp.steps_sha256);
        assert_eq!(appr.list_sha256, fp.list_sha256);
    }

    #[test]
    fn recipient_exclusions_cover_all_reasons() {
        let conn = setup_db();
        add_suppression(&conn, "blocked@acme.example", "manual", None).unwrap();
        add_suppression(&conn, "@nope.example", "manual", None).unwrap();
        // Record a previously emailed recipient in Sent folder for acc1.
        conn.execute(
            "INSERT INTO folders (account_id, name, folder_type) VALUES ('acc1', 'Sent', 'sent')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid, to_list, date)
             VALUES ('acc1', 'Sent', 1, '[{\"email\":\"old@harbor.example\"}]', '2026-10-01T10:00:00Z')",
            [],
        )
        .unwrap();

        let c = create_campaign(&conn, sample_create("acc1"), "agent").unwrap();
        let res = add_recipients(
            &conn,
            &c.summary.id,
            &[
                rec("good@harbor.example", "Good", "Harbor"),
                rec("good@harbor.example", "Good", "Harbor"), // duplicate
                rec("not-an-email", "Bad", "BadCo"),           // invalid_address
                rec("blocked@acme.example", "Blk", "Acme"),    // suppressed_address
                rec("anyone@nope.example", "No", "Nope"),      // suppressed_domain
                rec("old@harbor.example", "Old", "Harbor"),    // previously_emailed
                rec("blank@harbor.example", "Blank", ""),      // missing_slot:company
            ],
            "agent",
        )
        .unwrap();

        assert_eq!(res.added, 1);
        let reasons: Vec<&str> = res.excluded.iter().map(|e| e.reason.as_str()).collect();
        assert_eq!(
            reasons,
            vec![
                "duplicate",
                "invalid_address",
                "suppressed_address",
                "suppressed_domain",
                "previously_emailed",
                "missing_slot:company",
            ]
        );
    }

    #[test]
    fn delta_approval_flow_and_reapproval_on_edit() {
        let mut conn = setup_db();
        let c = create_campaign(&conn, sample_create("acc1"), "agent").unwrap();
        add_recipients(
            &conn,
            &c.summary.id,
            &[
                rec("a@acme.example", "A", "Acme"),
                rec("b@acme.example", "B", "Acme"),
            ],
            "agent",
        )
        .unwrap();
        let fp1 = compute_campaign_fingerprints(&conn, &c.summary.id).unwrap();
        approve_campaign(&mut conn, &c.summary.id, &fp1.steps_sha256, &fp1.list_sha256, "desktop")
            .unwrap();

        // Adding a new recipient pauses for delta approval.
        let add_res = add_recipients(
            &conn,
            &c.summary.id,
            &[rec("c@acme.example", "C", "Acme")],
            "agent",
        )
        .unwrap();
        assert!(add_res.triggered_reapproval);
        let detail = get_campaign_detail(&conn, &c.summary.id).unwrap().unwrap();
        assert_eq!(detail.summary.status, "paused");
        assert!(detail.summary.needs_reapproval);
        assert_eq!(detail.summary.reapproval_kind.as_deref(), Some("delta"));

        let preview = preview_campaign(&conn, &c.summary.id, 3, Some(1)).unwrap();
        assert_eq!(preview.delta_new_count, 1);
        assert_eq!(preview.previously_approved_count, 2);
        assert_eq!(preview.samples.len(), 1);
        assert_eq!(preview.samples[0].email, "c@acme.example");

        // Approving the delta records the new list hash and unpauses.
        let appr2 = approve_campaign(
            &mut conn,
            &c.summary.id,
            &preview.steps_sha256,
            &preview.list_sha256,
            "remote",
        )
        .unwrap();
        assert_eq!(appr2.approval_kind, "delta");
        assert_eq!(appr2.recipient_count, 1);
        assert_ne!(appr2.list_sha256, fp1.list_sha256);

        let detail2 = get_campaign_detail(&conn, &c.summary.id).unwrap().unwrap();
        assert!(!detail2.summary.needs_reapproval);
        assert_eq!(detail2.summary.status, "approved");
    }

    #[test]
    fn managed_claim_skips_unverified_mailboxes_and_fails_closed_without_view() {
        let mut conn = setup_db();
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        let now = offset.with_ymd_and_hms(2026, 11, 30, 10, 0, 0).unwrap().with_timezone(&Utc);
        let id = create_campaign(&conn, sample_create("acc1"), "agent").unwrap().summary.id;
        add_recipients(&conn, &id, &[
            rec("held@acme.example", "Held", "Acme"),
            rec("good@acme.example", "Good", "Acme"),
        ], "agent").unwrap();
        let fp = compute_campaign_fingerprints(&conn, &id).unwrap();
        approve_campaign(&mut conn, &id, &fp.steps_sha256, &fp.list_sha256, "desktop").unwrap();
        set_setting(&conn, "require_verified_mailbox", "1").unwrap();
        assert!(claim_next_send(&mut conn, now, offset).is_err());
        conn.execute_batch(
            "CREATE TABLE cx_outreach_current(recipient_id INTEGER PRIMARY KEY, email TEXT);
             INSERT INTO cx_outreach_current SELECT id, 'wrong@acme.example' FROM campaign_recipients;"
        ).unwrap();
        assert!(claim_next_send(&mut conn, now, offset).unwrap().0.is_none());
        conn.execute("UPDATE cx_outreach_current SET email='good@acme.example'", []).unwrap();
        let claim = claim_next_send(&mut conn, now, offset).unwrap().0.unwrap();
        assert_eq!(claim.recipient_email, "good@acme.example");
    }

    pub(super) fn verdict(e: &email_check::Email, reasons: &[&str]) -> email_check::Verdict {
        email_check::Verdict {
            recipient_id: e.recipient_id,
            content_sha256: e.content_sha256.clone(),
            passed: reasons.is_empty(),
            reasons: reasons.iter().map(|r| r.to_string()).collect(),
        }
    }

    /// What a screen showing this campaign would send back.
    pub(super) fn on_screen(d: &CampaignDetail) -> Reviewed<'_> {
        Reviewed {
            steps_sha256: &d.steps_sha256,
            list_sha256: &d.list_sha256,
            terms_sha256: &d.terms_sha256,
            review_sha256: None,
        }
    }

    pub(super) fn approve_now(conn: &mut Connection, id: &str) {
        let fp = compute_campaign_fingerprints(conn, id).unwrap();
        approve_campaign(conn, id, &fp.steps_sha256, &fp.list_sha256, "desktop").unwrap();
    }

    #[test]
    fn only_checked_words_send_and_a_person_can_send_a_held_email_anyway() {
        let mut conn = setup_db();
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        let now = offset.with_ymd_and_hms(2026, 11, 30, 10, 0, 0).unwrap().with_timezone(&Utc);
        let id = create_campaign(&conn, sample_create("acc1"), "agent").unwrap().summary.id;
        add_recipients(&conn, &id, &[
            rec("held@acme.example", "Held", "Acme"),
            rec("new@beta.example", "New", "Beta"),
            rec("good@gamma.example", "Good", "Gamma"),
        ], "agent").unwrap();
        approve_now(&mut conn, &id);
        let check = |c: &Connection| get_campaign_detail(c, &id).unwrap().unwrap().email_check;
        assert!(check(&conn).is_none(), "off until something records a verdict");

        let mail = email_check::export(&conn, &id, None).unwrap();
        assert_eq!(mail.len(), 3);
        assert_eq!(mail[0].steps[0].subject, "Quick question for Acme");
        assert_eq!(mail[0].steps[1].subject, "Re: Quick question for Acme");
        let saved = email_check::record(&mut conn, &id, &[
            verdict(&mail[0], &["the subject is too long"]),
            verdict(&mail[2], &[]),
            // Someone else's recipient is ignored, never written.
            email_check::Verdict { recipient_id: 9999, ..verdict(&mail[2], &[]) },
        ]).unwrap();
        assert_eq!(saved, 2);
        let c = check(&conn).unwrap();
        assert_eq!((c.passed, c.held, c.unchecked, c.allowed), (1, 1, 1, 0));
        assert_eq!(c.emails[0].reasons, ["the subject is too long"]);
        assert_eq!(c.emails[1].state, "unchecked");
        assert_eq!(preview_campaign(&conn, &id, 3, None).unwrap().email_check.unwrap().held, 1);

        // The held and the unchecked email are ahead in line and block nobody.
        let first = claim_next_send(&mut conn, now, offset).unwrap().0.unwrap();
        assert_eq!(first.recipient_email, "good@gamma.example");
        complete_claimed_send(&mut conn, first.send_id, SendOutcome::Sent {
            message_id: "m1@local".into(), rendered_subject: first.rendered_subject,
        }).unwrap();
        // Completing stamps the real clock. Put it back on this test's day, or the
        // gap between sends would hide what the check does.
        let on = |c: &Connection, t: DateTime<Utc>| {
            c.execute("UPDATE campaign_sends SET sent_at=?1, claimed_at=?1", [t.to_rfc3339()]).unwrap();
        };
        on(&conn, now);
        let later = now + Duration::hours(1);
        assert!(claim_next_send(&mut conn, later, offset).unwrap().0.is_none());

        // Only a person, and only for the words on their screen.
        let (rid, sha) = (mail[0].recipient_id, mail[0].content_sha256.clone());
        for actor in ["mcp", "agent", "runner", ""] {
            assert!(email_check::allow(&mut conn, &id, rid, &sha, actor, |_| Vec::new()).is_err(), "{actor}");
        }
        for wrong in ["", "x", &mail[2].content_sha256, &"0".repeat(64)] {
            let e = email_check::allow(&mut conn, &id, rid, wrong, "desktop", |_| Vec::new()).unwrap_err();
            assert!(e.to_string().contains("fingerprint_mismatch"), "{e}");
        }
        assert!(claim_next_send(&mut conn, later, offset).unwrap().0.is_none());
        let after = email_check::allow(&mut conn, &id, rid, &sha, "remote", |_| Vec::new()).unwrap();
        assert_eq!(after.email_check.as_ref().unwrap().allowed, 1);
        assert_eq!((after.events[0].event_type.as_str(), after.events[0].actor.as_str()),
                   ("held_email_allowed", "remote"));
        // The next check run can't take a person's decision back.
        email_check::record(&mut conn, &id, &[verdict(&mail[0], &["the subject is too long"])]).unwrap();
        let second = claim_next_send(&mut conn, later, offset).unwrap().0.unwrap();
        assert_eq!(second.recipient_email, "held@acme.example");
        complete_claimed_send(&mut conn, second.send_id, SendOutcome::Sent {
            message_id: "m2@local".into(), rendered_subject: second.rendered_subject,
        }).unwrap();

        // One verdict covers the whole sequence, so a follow-up goes out on it.
        on(&conn, now);
        let friday = now + Duration::days(4);
        let follow = claim_next_send(&mut conn, friday, offset).unwrap().0.unwrap();
        assert_eq!(follow.step_order, 2);
    }

    #[test]
    fn an_edit_after_the_check_holds_the_email_until_it_is_checked_again() {
        let mut conn = setup_db();
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        let now = offset.with_ymd_and_hms(2026, 11, 30, 10, 0, 0).unwrap().with_timezone(&Utc);
        let id = create_campaign(&conn, sample_create("acc1"), "agent").unwrap().summary.id;
        add_recipients(&conn, &id, &[rec("sam@acme.example", "Sam", "Acme")], "agent").unwrap();
        let pass = |c: &mut Connection| {
            let mail = email_check::export(c, &id, None).unwrap();
            email_check::record(c, &id, &[verdict(&mail[0], &[])]).unwrap();
        };
        pass(&mut conn);
        let mut steps = sample_create("acc1").steps;
        steps[1].body_template = "We guarantee it, {{first_name}}.".into();
        update_campaign(&conn, &id, UpdateCampaignInput { steps: Some(steps), ..Default::default() }, "mcp").unwrap();
        approve_now(&mut conn, &id);
        let detail = get_campaign_detail(&conn, &id).unwrap().unwrap();
        assert_eq!(detail.email_check.as_ref().unwrap().unchecked, 1);
        assert!(detail.summary.next_send_at.is_none(), "nothing may send, so nothing is due");
        assert!(claim_next_send(&mut conn, now, offset).unwrap().0.is_none());

        // An older copy of CXMail, which doesn't know the rule, is stopped by the database.
        let old = "INSERT INTO campaign_sends(campaign_id,recipient_id,step_order,account_id,status)
                   SELECT campaign_id,id,1,'acc1',?1 FROM campaign_recipients";
        assert!(conn.execute(old, ["sending"]).unwrap_err().to_string().contains("has not passed its check"));
        conn.execute(old, ["pending"]).unwrap();
        assert!(conn.execute("UPDATE campaign_sends SET status='sending'", []).is_err());
        conn.execute("DELETE FROM campaign_sends", []).unwrap();

        pass(&mut conn);
        assert!(get_campaign_detail(&conn, &id).unwrap().unwrap().summary.next_send_at.is_some());
        assert!(claim_next_send(&mut conn, now, offset).unwrap().0.is_some());
        // Verdicts must say why, or say nothing is wrong. Never both.
        let mail = email_check::export(&conn, &id, None).unwrap();
        for bad in [
            email_check::Verdict { passed: true, ..verdict(&mail[0], &["a reason"]) },
            email_check::Verdict { passed: false, ..verdict(&mail[0], &[]) },
            email_check::Verdict { content_sha256: "short".into(), ..verdict(&mail[0], &[]) },
        ] {
            assert!(email_check::record(&mut conn, &id, &[bad]).is_err());
        }
    }

    #[test]
    fn a_follow_up_is_checked_with_the_subject_it_really_answers() {
        let mut conn = setup_db();
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        let now = offset.with_ymd_and_hms(2026, 11, 30, 10, 0, 0).unwrap().with_timezone(&Utc);
        let id = create_campaign(&conn, sample_create("acc1"), "agent").unwrap().summary.id;
        add_recipients(&conn, &id, &[rec("sam@acme.example", "Sam", "Acme")], "agent").unwrap();
        approve_now(&mut conn, &id);
        let first = claim_next_send(&mut conn, now, offset).unwrap().0.unwrap();
        complete_claimed_send(&mut conn, first.send_id, SendOutcome::Sent {
            message_id: "m1@local".into(), rendered_subject: first.rendered_subject,
        }).unwrap();
        conn.execute("UPDATE campaign_sends SET sent_at=?1, claimed_at=?1", [now.to_rfc3339()]).unwrap();
        let mut steps = sample_create("acc1").steps;
        steps[0].subject_template = Some("A new subject for {{company}}".into());
        update_campaign(&conn, &id, UpdateCampaignInput { steps: Some(steps), ..Default::default() }, "mcp").unwrap();
        approve_now(&mut conn, &id);

        let mail = email_check::export(&conn, &id, None).unwrap();
        email_check::record(&mut conn, &id, &[verdict(&mail[0], &[])]).unwrap();
        assert_eq!(get_campaign_detail(&conn, &id).unwrap().unwrap().email_check.unwrap().passed, 1);
        let follow = claim_next_send(&mut conn, now + Duration::days(4), offset).unwrap().0.unwrap();
        assert_eq!(follow.rendered_subject, "Re: Quick question for Acme");
        assert_eq!(mail[0].steps[1].subject, follow.rendered_subject);
    }

    #[test]
    fn a_release_is_refused_for_words_the_campaign_no_longer_sends() {
        let mut conn = setup_db();
        let id = create_campaign(&conn, sample_create("acc1"), "agent").unwrap().summary.id;
        add_recipients(&conn, &id, &[rec("sam@acme.example", "Sam", "Acme")], "agent").unwrap();
        let old = email_check::export(&conn, &id, None).unwrap().remove(0);
        email_check::record(&mut conn, &id, &[verdict(&old, &["the subject is too long"])]).unwrap();
        let mut steps = sample_create("acc1").steps;
        steps[1].body_template = "Something else, {{first_name}}.".into();
        update_campaign(&conn, &id, UpdateCampaignInput { steps: Some(steps), ..Default::default() }, "mcp").unwrap();
        let e = email_check::allow(&mut conn, &id, old.recipient_id, &old.content_sha256, "desktop", |_| Vec::new());
        assert!(e.unwrap_err().to_string().contains("fingerprint_mismatch"));
        let released: i64 = conn.query_row(
            "SELECT count(*) FROM campaign_email_checks WHERE allowed_by IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(released, 0);
    }

    #[test]
    fn a_half_finished_upgrade_never_turns_the_check_on() {
        let mut conn = setup_db();
        let id = create_campaign(&conn, sample_create("acc1"), "agent").unwrap().summary.id;
        add_recipients(&conn, &id, &[rec("sam@acme.example", "Sam", "Acme")], "agent").unwrap();
        let mail = email_check::export(&conn, &id, None).unwrap();
        conn.execute_batch("DROP TRIGGER campaign_email_check_update").unwrap();
        assert!(email_check::record(&mut conn, &id, &[verdict(&mail[0], &[])]).is_err());
        assert!(!email_check::required(&conn).unwrap());
        email_check::migrate(&conn).unwrap();
        assert_eq!(email_check::record(&mut conn, &id, &[verdict(&mail[0], &[])]).unwrap(), 1);
        // The upgrade itself is all or nothing. This one fails after its first table.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE VIEW campaign_sends AS SELECT 'sent' AS status").unwrap();
        assert!(email_check::migrate(&conn).is_err());
        let made: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='campaign_email_checks'", [], |r| r.get(0)).unwrap();
        assert_eq!(made, 0);
    }

    #[test]
    fn claim_before_send_never_retries_ambiguity_and_enforces_cap_across_campaigns() {
        let mut conn = setup_db();
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        // Monday 2026-11-30 10:00 local (-05:00) = 15:00 UTC
        let t0 = offset
            .with_ymd_and_hms(2026, 11, 30, 10, 0, 0)
            .unwrap()
            .with_timezone(&Utc);

        let mut cfg1 = sample_create("acc1");
        cfg1.daily_cap = Some(2);
        cfg1.min_gap_seconds = Some(60);
        cfg1.max_gap_seconds = Some(60);
        let c1 = create_campaign(&conn, cfg1, "agent").unwrap();
        add_recipients(
            &conn,
            &c1.summary.id,
            &[
                rec("one@acme.example", "One", "Acme"),
                rec("two@acme.example", "Two", "Acme"),
            ],
            "agent",
        )
        .unwrap();
        let fp1 = compute_campaign_fingerprints(&conn, &c1.summary.id).unwrap();
        approve_campaign(&mut conn, &c1.summary.id, &fp1.steps_sha256, &fp1.list_sha256, "desktop")
            .unwrap();

        let mut cfg2 = sample_create("acc1");
        cfg2.name = "Second campaign".into();
        cfg2.daily_cap = Some(2);
        cfg2.min_gap_seconds = Some(60);
        cfg2.max_gap_seconds = Some(60);
        let c2 = create_campaign(&conn, cfg2, "agent").unwrap();
        add_recipients(
            &conn,
            &c2.summary.id,
            &[rec("three@harbor.example", "Three", "Harbor")],
            "agent",
        )
        .unwrap();
        let fp2 = compute_campaign_fingerprints(&conn, &c2.summary.id).unwrap();
        approve_campaign(&mut conn, &c2.summary.id, &fp2.steps_sha256, &fp2.list_sha256, "desktop")
            .unwrap();

        // 1. Claim first send -> status is `sending` immediately.
        let (claimed1, _) = claim_next_send(&mut conn, t0, offset).unwrap();
        let claimed1 = claimed1.expect("first send claimed");
        assert_eq!(claimed1.recipient_email, "one@acme.example");

        // Gap not elapsed -> nothing claimed 30s later.
        let (none_yet, _) =
            claim_next_send(&mut conn, t0 + Duration::seconds(30), offset).unwrap();
        assert!(none_yet.is_none(), "min_gap_seconds must block immediate second send");

        // Mark first send ambiguous (`unknown`) — must NEVER be retried!
        complete_claimed_send_at(
            &mut conn,
            claimed1.send_id,
            SendOutcome::Unknown("timeout".into()),
            t0 + Duration::seconds(1),
        )
        .unwrap();

        // 65s later: `one@acme.example` must NOT be retried; `two@acme.example` is claimed.
        let (claimed2, _) =
            claim_next_send(&mut conn, t0 + Duration::seconds(65), offset).unwrap();
        let claimed2 = claimed2.expect("second recipient claimed");
        assert_eq!(claimed2.recipient_email, "two@acme.example");
        let stored: String = conn.query_row(
            "SELECT rendered_body_plain FROM campaign_sends WHERE id=?1",
            [claimed2.send_id],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(stored, claimed2.rendered_body_plain);
        complete_claimed_send_at(
            &mut conn,
            claimed2.send_id,
            SendOutcome::Sent {
                message_id: "<m2@try.northwind.example>".into(),
                rendered_subject: claimed2.rendered_subject.clone(),
            },
            t0 + Duration::seconds(66),
        )
        .unwrap();

        // Now acc1 has 2 sends today (1 unknown + 1 sent) == daily_cap (2).
        // Campaign 2 sharing acc1 MUST be blocked by the cross-campaign daily cap!
        let (blocked_by_cap, _) =
            claim_next_send(&mut conn, t0 + Duration::seconds(200), offset).unwrap();
        assert!(
            blocked_by_cap.is_none(),
            "daily_cap must be counted across all campaigns on the sender account"
        );
    }

    fn child_rows(conn: &Connection, id: &str) -> i64 {
        [
            "campaign_steps",
            "campaign_recipients",
            "campaign_sends",
            "campaign_approvals",
            "campaign_events",
        ]
        .iter()
        .map(|t| {
            conn.query_row(
                &format!("SELECT COUNT(*) FROM {t} WHERE campaign_id = ?1"),
                params![id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
        })
        .sum()
    }

    fn draft_with_recipients(conn: &Connection) -> String {
        let c = create_campaign(conn, sample_create("acc1"), "mcp").unwrap();
        add_recipients(
            conn,
            &c.summary.id,
            &[
                rec("one@acme.example", "One", "Acme"),
                rec("two@acme.example", "Two", "Acme"),
            ],
            "mcp",
        )
        .unwrap();
        c.summary.id
    }

    fn insert_send_row(conn: &Connection, id: &str, status: &str) {
        let rid: i64 = conn
            .query_row(
                "SELECT id FROM campaign_recipients WHERE campaign_id = ?1 LIMIT 1",
                params![id],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO campaign_sends (campaign_id, recipient_id, step_order, account_id, status)
             VALUES (?1, ?2, 1, 'acc1', ?3)",
            params![id, rid, status],
        )
        .unwrap();
    }

    #[test]
    fn delete_removes_a_draft_with_its_recipients_steps_and_events() {
        let conn = setup_db();
        let id = draft_with_recipients(&conn);
        assert!(child_rows(&conn, &id) >= 5, "steps, recipients and events exist");
        let deleted = delete_campaign(&conn, &id, "desktop").unwrap();
        assert_eq!(deleted.id, id);
        assert_eq!(deleted.name, "Q4 Pilot");
        assert_eq!(deleted.counts.sends_total, 0);
        assert!(get_campaign_detail(&conn, &id).unwrap().is_none());
        assert_eq!(child_rows(&conn, &id), 0, "no orphaned child rows");
        let err = delete_campaign(&conn, &id, "desktop").unwrap_err();
        assert!(err.to_string().contains("not found"), "{err}");
    }

    #[test]
    fn delete_refuses_any_campaign_with_a_send_row() {
        let conn = setup_db();
        for (status, n) in [("failed", 1), ("unknown", 1), ("sent", 2)] {
            let id = draft_with_recipients(&conn);
            conn.execute("UPDATE campaigns SET status = 'stopped' WHERE id = ?1", params![id])
                .unwrap();
            insert_send_row(&conn, &id, status);
            if n == 2 {
                let rid: i64 = conn
                    .query_row(
                        "SELECT MAX(id) FROM campaign_recipients WHERE campaign_id = ?1",
                        params![id],
                        |r| r.get(0),
                    )
                    .unwrap();
                conn.execute(
                    "INSERT INTO campaign_sends (campaign_id, recipient_id, step_order, account_id, status)
                     VALUES (?1, ?2, 1, 'acc1', 'sent')",
                    params![id, rid],
                )
                .unwrap();
            }
            let summary = get_campaign_summary(&conn, &id).unwrap().unwrap();
            assert_eq!(summary.counts.sends_total, n);
            for actor in ["desktop", "remote", "mcp"] {
                let err = delete_campaign(&conn, &id, actor).unwrap_err().to_string();
                let expected = format!(
                    "This campaign has already sent {n} email{}; stop it instead so its history is kept.",
                    if n == 1 { "" } else { "s" }
                );
                assert_eq!(err, expected, "{status} row, actor {actor}");
            }
            assert!(get_campaign_detail(&conn, &id).unwrap().is_some(), "history kept");
        }
    }

    #[test]
    fn delete_refuses_while_sending_even_with_zero_sends() {
        let conn = setup_db();
        let id = draft_with_recipients(&conn);
        conn.execute("UPDATE campaigns SET status = 'sending' WHERE id = ?1", params![id])
            .unwrap();
        let err = delete_campaign(&conn, &id, "desktop").unwrap_err().to_string();
        assert!(err.contains("sending right now"), "{err}");
        assert!(get_campaign_detail(&conn, &id).unwrap().is_some());
    }

    #[test]
    fn delete_allows_a_stopped_campaign_that_never_sent() {
        let conn = setup_db();
        let id = draft_with_recipients(&conn);
        stop_campaign(&conn, &id, "mcp").unwrap();
        let summary = get_campaign_summary(&conn, &id).unwrap().unwrap();
        assert_eq!((summary.status.as_str(), summary.counts.sends_total), ("stopped", 0));
        delete_campaign(&conn, &id, "remote").unwrap();
        assert!(get_campaign_detail(&conn, &id).unwrap().is_none());
        assert_eq!(child_rows(&conn, &id), 0);
    }

    #[test]
    fn people_may_delete_an_approved_campaign_before_its_first_send() {
        let mut conn = setup_db();
        let id = draft_with_recipients(&conn);
        let fp = compute_campaign_fingerprints(&conn, &id).unwrap();
        approve_campaign(&mut conn, &id, &fp.steps_sha256, &fp.list_sha256, "desktop").unwrap();
        delete_campaign(&conn, &id, "desktop").unwrap();
        assert_eq!(child_rows(&conn, &id), 0, "the approval row goes with it");
    }

    #[test]
    fn agents_may_delete_only_unapproved_drafts_or_stopped_campaigns() {
        let mut conn = setup_db();
        // A draft the agent made, and one it stopped: both deletable.
        let draft = draft_with_recipients(&conn);
        delete_campaign(&conn, &draft, "mcp").unwrap();
        let stopped = draft_with_recipients(&conn);
        stop_campaign(&conn, &stopped, "mcp").unwrap();
        delete_campaign(&conn, &stopped, "mcp").unwrap();

        // Approved by a person, never sent: the agent is refused at every stage.
        let approved = draft_with_recipients(&conn);
        let fp = compute_campaign_fingerprints(&conn, &approved).unwrap();
        approve_campaign(&mut conn, &approved, &fp.steps_sha256, &fp.list_sha256, "remote")
            .unwrap();
        let err = delete_campaign(&conn, &approved, "mcp").unwrap_err().to_string();
        assert!(err.contains("draft or stopped"), "{err}");
        pause_campaign(&conn, &approved, "agent_paused", "mcp").unwrap();
        let err = delete_campaign(&conn, &approved, "mcp").unwrap_err().to_string();
        assert!(err.contains("draft or stopped"), "{err}");
        stop_campaign(&conn, &approved, "mcp").unwrap();
        let err = delete_campaign(&conn, &approved, "agent").unwrap_err().to_string();
        assert!(err.contains("only a person can delete it"), "{err}");
        // Unknown actors fail safe to the agent rules.
        assert!(delete_campaign(&conn, &approved, "").is_err());
        assert!(delete_campaign(&conn, &approved, "Desktop").is_err());
        assert!(get_campaign_detail(&conn, &approved).unwrap().is_some());
        // The person can.
        delete_campaign(&conn, &approved, "desktop").unwrap();
    }

    /// The phone's alert (`remote/notifications.py`) reads this exact event, and
    /// promises it at the expiry itself: outside the sending window, on a weekend.
    #[test]
    fn expired_approval_logs_one_runner_pause_outside_the_sending_window() {
        let mut conn = setup_db();
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        let c = create_campaign(&conn, sample_create("acc1"), "agent").unwrap();
        let id = c.summary.id.clone();
        add_recipients(&conn, &id, &[rec("one@acme.example", "One", "Acme")], "agent").unwrap();
        let fp = compute_campaign_fingerprints(&conn, &id).unwrap();
        approve_campaign(&mut conn, &id, &fp.steps_sha256, &fp.list_sha256, "remote").unwrap();
        // Saturday, 23:00 local.
        let expiry = offset.with_ymd_and_hms(2027, 1, 23, 23, 0, 0).unwrap().with_timezone(&Utc);
        conn.execute(
            "UPDATE campaign_approvals SET expires_at = ?1 WHERE campaign_id = ?2",
            params![expiry.to_rfc3339(), id],
        )
        .unwrap();
        let pauses = |conn: &Connection| -> Vec<(String, String)> {
            conn.prepare("SELECT actor, detail_json FROM campaign_events WHERE event_type = 'campaign_paused'")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        claim_next_send(&mut conn, expiry - Duration::seconds(1), offset).unwrap();
        assert!(pauses(&conn).is_empty());
        for tick in 0..3 {
            claim_next_send(&mut conn, expiry + Duration::seconds(tick * 30), offset).unwrap();
        }
        assert_eq!(
            pauses(&conn),
            vec![("runner".to_string(), r#"{"reason":"approval_expired"}"#.to_string())]
        );
        // Resume refuses it and a new approval restarts it, which is what the phone offers.
        conn.execute("UPDATE campaign_approvals SET expires_at = '2026-01-01T00:00:00+00:00'", [])
            .unwrap();
        let shown = get_campaign_detail(&conn, &id).unwrap().unwrap();
        assert!(resume_campaign(&mut conn, &id, on_screen(&shown), "remote").is_err());
        approve_campaign(&mut conn, &id, &fp.steps_sha256, &fp.list_sha256, "remote").unwrap();
        let renewed = get_campaign_summary(&conn, &id).unwrap().unwrap();
        assert_eq!((renewed.status.as_str(), renewed.pause_reason), ("approved", None));
    }

    #[test]
    fn approving_is_bound_to_the_schedule_sender_and_standing_on_screen() {
        let mut conn = setup_db();
        let id = draft_with_recipients(&conn);
        let look = |c: &Connection| get_campaign_detail(c, &id).unwrap().unwrap();
        let stale = |c: &mut Connection, seen: &CampaignDetail, what: &str| {
            let e = approve_reviewed_campaign(c, &id, on_screen(seen), "desktop").unwrap_err().to_string();
            assert!(e.contains("fingerprint_mismatch"), "{what}: {e}");
            assert!(load_latest_approval(c, &id).unwrap().is_none(), "{what}");
        };
        for change in [
            "UPDATE campaigns SET start_date='2027-02-01'",
            "UPDATE campaigns SET start_date=NULL",
            "UPDATE campaigns SET daily_cap=daily_cap+1",
            "UPDATE campaigns SET min_gap_seconds=min_gap_seconds+1",
            "UPDATE campaigns SET max_gap_seconds=max_gap_seconds+1",
            "UPDATE campaigns SET window_days='6,7'",
            "UPDATE campaigns SET window_start_hour=window_start_hour+1",
            "UPDATE campaigns SET window_end_hour=window_end_hour-1",
            "UPDATE campaigns SET approval_ttl_days=approval_ttl_days+1",
            "UPDATE campaigns SET show_postal_address=1-show_postal_address",
            "UPDATE campaigns SET show_postal_address=1",
            "UPDATE campaign_settings SET value='2 Other Street' WHERE key='postal_address'",
            "UPDATE accounts SET display_name='Somebody Else'",
            "UPDATE accounts SET email='moved@studio.example' WHERE id='acc1'",
        ] {
            let seen = look(&conn);
            // Setting what is already so is not a change.
            conn.execute(change, []).unwrap();
            if look(&conn).terms_sha256 == seen.terms_sha256 {
                panic!("not covered: {change}");
            }
            stale(&mut conn, &seen, change);
        }
        // What the preview shows is what the detail shows, and it approves.
        let now = look(&conn);
        let shown = preview_campaign(&conn, &id, 1, None).unwrap();
        assert_eq!(shown.terms_sha256, now.terms_sha256);
        assert!(approve_reviewed_campaign(&mut conn, &id, Reviewed { terms_sha256: "", ..on_screen(&now) }, "remote").is_err());
        approve_reviewed_campaign(&mut conn, &id, on_screen(&now), "desktop").unwrap();
        // The same yes, sent twice, counts once.
        assert!(approve_reviewed_campaign(&mut conn, &id, on_screen(&now), "desktop").is_err());
    }

    #[test]
    fn an_old_yes_never_restarts_a_campaign_paused_since() {
        let mut conn = setup_db();
        let id = draft_with_recipients(&conn);
        approve_now(&mut conn, &id);
        let look = |c: &Connection| get_campaign_detail(c, &id).unwrap().unwrap();
        let refused = |r: Result<(), AppError>| {
            let e = r.unwrap_err().to_string();
            assert!(e.contains("fingerprint_mismatch"), "{e}");
        };

        // The first send moves it to `sending`, which changes nothing a person agreed to.
        let before = look(&conn);
        conn.execute("UPDATE campaigns SET status='sending', updated_at='2026-12-01 09:00:00'", []).unwrap();
        assert_eq!(look(&conn).terms_sha256, before.terms_sha256);

        // Approving on one device while another pauses it.
        let open = look(&conn);
        pause_campaign(&conn, &id, "desktop_pause", "desktop").unwrap();
        refused(approve_reviewed_campaign(&mut conn, &id, on_screen(&open), "remote").map(drop));
        assert_eq!(look(&conn).summary.status, "paused");

        // Resuming a pause that has since ended and begun again, all within a second.
        let open = look(&conn);
        resume_campaign(&mut conn, &id, on_screen(&open), "desktop").unwrap();
        pause_campaign(&conn, &id, "desktop_pause", "desktop").unwrap();
        refused(resume_campaign(&mut conn, &id, on_screen(&open), "remote").map(drop));
        assert_eq!(look(&conn).summary.status, "paused");

        // Moving the start date behind the question.
        let open = look(&conn);
        conn.execute("UPDATE campaigns SET start_date='2027-02-01'", []).unwrap();
        refused(resume_campaign(&mut conn, &id, on_screen(&open), "remote").map(drop));

        // The approval now lasts longer than the one on screen, and nothing else differs.
        let open = look(&conn);
        conn.execute("UPDATE campaign_approvals SET expires_at='2027-12-01T00:00:00+00:00'", []).unwrap();
        refused(resume_campaign(&mut conn, &id, on_screen(&open), "remote").map(drop));
        let open = look(&conn);
        assert_eq!(resume_campaign(&mut conn, &id, on_screen(&open), "remote").unwrap().summary.status, "approved");
    }

    #[test]
    fn a_change_waiting_behind_an_approval_needs_its_own() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static WAITING: AtomicBool = AtomicBool::new(false);
        let file = std::env::temp_dir().join(format!("cxmail-race-{}.db", uuid::Uuid::new_v4()));
        setup_db().execute("VACUUM INTO ?1", [file.to_str().unwrap()]).unwrap();
        let open = || {
            let c = Connection::open(&file).unwrap();
            c.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
            c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;").unwrap();
            c
        };
        type Change = fn(&Connection, &str);
        let changes: [(&str, Change); 2] = [
            ("limit", |c, id| {
                let input = UpdateCampaignInput { daily_cap: Some(49), ..Default::default() };
                update_campaign(c, id, input, "mcp").unwrap();
            }),
            ("people", |c, id| {
                add_recipients(c, id, &[rec("late@new.example", "Late", "New")], "mcp").unwrap();
            }),
        ];
        for (what, change) in changes {
            let mut me = open();
            let id = draft_with_recipients(&me);
            let shown = get_campaign_detail(&me, &id).unwrap().unwrap();
            assert_ne!(shown.summary.daily_cap, 49);
            let theirs = open();
            theirs
                .busy_handler(Some(|tries| {
                    WAITING.store(true, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    tries < 2000
                }))
                .unwrap();
            WAITING.store(false, Ordering::SeqCst);
            std::thread::scope(|scope| {
                let tx = me.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
                let id = &id;
                let agent = scope.spawn(move || change(&theirs, id));
                // Approve only once the change is at the lock, having read whatever it reads first.
                while !WAITING.load(Ordering::SeqCst) {
                    assert!(!agent.is_finished(), "{what} never waited for the approval");
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                approve_locked(&tx, id, on_screen(&shown), "desktop").unwrap();
                tx.commit().unwrap();
                agent.join().unwrap();
            });
            let now = get_campaign_summary(&me, &id).unwrap().unwrap();
            assert!(now.needs_reapproval, "{what} changed under an approval that never saw it");
        }
        for end in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{end}", file.display()));
        }
    }

    #[test]
    fn tamper_triggers_fingerprint_mismatch_before_send() {
        let mut conn = setup_db();
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        let t0 = offset
            .with_ymd_and_hms(2026, 11, 30, 10, 0, 0)
            .unwrap()
            .with_timezone(&Utc);
        let c = create_campaign(&conn, sample_create("acc1"), "agent").unwrap();
        add_recipients(
            &conn,
            &c.summary.id,
            &[rec("one@acme.example", "One", "Acme")],
            "agent",
        )
        .unwrap();
        let fp = compute_campaign_fingerprints(&conn, &c.summary.id).unwrap();
        approve_campaign(&mut conn, &c.summary.id, &fp.steps_sha256, &fp.list_sha256, "desktop")
            .unwrap();

        // Directly tamper with step body in SQLite without re-approving.
        conn.execute(
            "UPDATE campaign_steps SET body_template = 'TAMPERED' WHERE campaign_id = ?1 AND step_order = 1",
            params![c.summary.id],
        )
        .unwrap();

        let (claimed, notices) = claim_next_send(&mut conn, t0, offset).unwrap();
        assert!(claimed.is_none(), "runner must refuse tampered campaign");
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].reason, "fingerprint_mismatch");

        let detail = get_campaign_detail(&conn, &c.summary.id).unwrap().unwrap();
        assert_eq!(detail.summary.status, "paused");
        assert_eq!(
            detail.summary.pause_reason.as_deref(),
            Some("fingerprint_mismatch")
        );
    }

    // ─── Start date ──────────────────────────────────────────────────────────

    fn local_offset() -> FixedOffset {
        *Local::now().fixed_offset().offset()
    }

    /// 10:00 local on `date`, as UTC (inside every 7-day 8–18 window).
    fn at_ten(date: NaiveDate) -> DateTime<Utc> {
        local_offset()
            .from_local_datetime(&date.and_hms_opt(10, 0, 0).unwrap())
            .unwrap()
            .with_timezone(&Utc)
    }

    /// An approved campaign (every day of the week, so the date alone decides)
    /// whose start date is `days_out` days from today.
    fn approved_with_start(conn: &mut Connection, days_out: i64) -> (String, NaiveDate) {
        let start = Local::now().date_naive() + Duration::days(days_out);
        let mut cfg = sample_create("acc1");
        cfg.window_days = Some("1,2,3,4,5,6,7".into());
        cfg.start_date = Some(start.to_string());
        let c = create_campaign(conn, cfg, "mcp").unwrap();
        add_recipients(
            conn,
            &c.summary.id,
            &[rec("one@acme.example", "One", "Acme")],
            "mcp",
        )
        .unwrap();
        let fp = compute_campaign_fingerprints(conn, &c.summary.id).unwrap();
        approve_campaign(conn, &c.summary.id, &fp.steps_sha256, &fp.list_sha256, "desktop")
            .unwrap();
        (c.summary.id, start)
    }

    // ─── Postal address line ─────────────────────────────────────────────────

    const ADDRESS: &str = "123 Main St, Austin, TX 78701";

    #[test]
    fn a_person_can_hide_the_address_without_undoing_the_approval() {
        let mut conn = setup_db();
        let (id, start) = approved_with_start(&mut conn, 0);
        conn.execute("UPDATE campaigns SET updated_at = '2020-01-01 00:00:00'", []).unwrap();
        let before = get_campaign_detail(&conn, &id).unwrap().unwrap();
        assert!(before.summary.show_postal_address, "shown unless someone hides it");
        let body = |conn: &Connection| {
            let p = preview_campaign(conn, &id, 3, None).unwrap();
            (p.show_postal_address, p.postal_address, p.samples[0].steps[0].body_plain.clone())
        };
        let (shown, _, text) = body(&conn);
        assert!(shown && text.ends_with(&format!("no thanks\" and I won't email again.\n{ADDRESS}")), "{text}");

        for agent in ["mcp", "agent", "runner"] {
            let err = set_campaign_show_postal_address(&mut conn, &id, false, agent).unwrap_err();
            assert!(err.to_string().contains("only a person"), "{agent}: {err}");
        }
        let hidden = set_campaign_show_postal_address(&mut conn, &id, false, "remote").unwrap();
        assert!(!hidden.summary.show_postal_address);
        assert_eq!(hidden.summary.status, "approved");
        assert!(!hidden.summary.needs_reapproval);
        assert_eq!(hidden.summary.updated_at, before.summary.updated_at, "prepared wording must not go stale");
        assert_eq!((&hidden.steps_sha256, &hidden.list_sha256), (&before.steps_sha256, &before.list_sha256));

        let (shown, saved, text) = body(&conn);
        assert_eq!((shown, saved.as_deref()), (false, Some(ADDRESS)), "the saved address stays");
        assert!(text.ends_with("no thanks\" and I won't email again."), "{text}");

        let steps = preview_campaign(&conn, &id, 3, None).unwrap().samples.remove(0).steps;
        assert!(steps.len() > 1 && steps.iter().all(|s| !s.body_plain.contains(ADDRESS)), "follow-ups too");
        // What leaves is what the preview showed.
        let (first, _) = claim_next_send(&mut conn, at_ten(start), local_offset()).unwrap();
        assert_eq!(first.expect("still approved").rendered_body_plain, text);

        // Repeating it changes nothing; showing it again puts it back.
        set_campaign_show_postal_address(&mut conn, &id, false, "desktop").unwrap();
        set_campaign_show_postal_address(&mut conn, &id, true, "desktop").unwrap();
        assert!(body(&conn).2.ends_with(ADDRESS));
        let events: Vec<String> = conn
            .prepare("SELECT event_type || ' ' || actor FROM campaign_events WHERE event_type LIKE 'mailing%' ORDER BY id")
            .unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(events, ["mailing_address_hidden remote", "mailing_address_shown desktop"]);
    }

    #[test]
    fn hiding_the_address_is_per_campaign_and_never_replaces_saving_one() {
        let mut conn = setup_db();
        let (id, start) = approved_with_start(&mut conn, 0);
        let other = create_campaign(&mut conn, sample_create("acc1"), "mcp").unwrap().summary.id;
        set_campaign_show_postal_address(&mut conn, &id, false, "desktop").unwrap();
        assert!(get_campaign_summary(&conn, &other).unwrap().unwrap().show_postal_address);

        set_postal_address(&conn, "").unwrap();
        let p = preview_campaign(&conn, &id, 1, None).unwrap();
        assert!(p.blockers.iter().any(|b| b.contains("postal address")), "{:?}", p.blockers);
        let fp = compute_campaign_fingerprints(&conn, &id).unwrap();
        assert!(approve_campaign(&mut conn, &id, &fp.steps_sha256, &fp.list_sha256, "desktop").is_err());
        assert!(claim_next_send(&mut conn, at_ten(start), local_offset()).unwrap().0.is_none());

        stop_campaign(&conn, &id, "desktop").unwrap();
        let err = set_campaign_show_postal_address(&mut conn, &id, true, "desktop").unwrap_err();
        assert!(err.to_string().contains("stopped"), "{err}");
        assert!(set_campaign_show_postal_address(&mut conn, "missing", true, "desktop").is_err());
    }

    #[test]
    fn an_older_mac_that_never_sends_the_switch_reads_as_shown() {
        let mut conn = setup_db();
        let (id, _) = approved_with_start(&mut conn, 0);
        let mut raw = serde_json::to_value(get_campaign_summary(&conn, &id).unwrap()).unwrap();
        assert_eq!(raw["show_postal_address"], true);
        raw.as_object_mut().unwrap().remove("show_postal_address");
        assert!(serde_json::from_value::<CampaignSummary>(raw).unwrap().show_postal_address);
    }

    #[test]
    fn nothing_is_claimed_before_the_start_date_and_sending_begins_on_it() {
        let mut conn = setup_db();
        // 20 days out: past the 14-day TTL counted from today, so this also
        // proves expiry is anchored to the start date.
        let (id, start) = approved_with_start(&mut conn, 20);

        let summary = get_campaign_summary(&conn, &id).unwrap().unwrap();
        assert_eq!(summary.status, "approved");
        assert!(summary.scheduled, "approved + future start date reads as scheduled");
        assert_eq!(summary.start_date.as_deref(), Some(start.to_string().as_str()));
        let next = parse_utc(summary.next_send_at.as_deref().unwrap()).unwrap();
        assert!(next >= start_opens_utc(start, 8), "next send estimate respects the start date");
        let approval = summary.latest_approval.unwrap();
        assert_eq!(approval.start_date.as_deref(), Some(start.to_string().as_str()));
        let expires = parse_utc(&approval.expires_at).unwrap();
        assert!(expires >= start_opens_utc(start, 8) + Duration::days(14));

        for days_before in [19, 1] {
            let (claimed, notices) =
                claim_next_send(&mut conn, at_ten(start - Duration::days(days_before)), local_offset())
                    .unwrap();
            assert!(claimed.is_none(), "{days_before} day(s) before the start date must not send");
            assert!(notices.is_empty(), "waiting is not a pause: {notices:?}");
        }
        let still = get_campaign_summary(&conn, &id).unwrap().unwrap();
        assert_eq!(still.status, "approved");
        assert_eq!(still.counts.sends_total, 0);

        let (claimed, _) = claim_next_send(&mut conn, at_ten(start), local_offset()).unwrap();
        let claimed = claimed.expect("the start date's window sends");
        assert_eq!(claimed.campaign_id, id);
    }

    #[test]
    fn a_corrupt_stored_start_date_fails_closed() {
        let mut conn = setup_db();
        let (id, start) = approved_with_start(&mut conn, 2);
        conn.execute(
            "UPDATE campaigns SET start_date = 'soon' WHERE id = ?1",
            params![id],
        )
        .unwrap();
        let (claimed, _) =
            claim_next_send(&mut conn, at_ten(start + Duration::days(5)), local_offset()).unwrap();
        assert!(claimed.is_none());
    }

    #[test]
    fn agents_may_only_push_an_approved_start_date_later_and_within_the_approval() {
        let mut conn = setup_db();
        let (id, start) = approved_with_start(&mut conn, 5);

        let earlier = (start - Duration::days(1)).to_string();
        let err = set_campaign_start_date(&mut conn, &id, Some(&earlier), "mcp").unwrap_err();
        assert!(err.to_string().contains("only move"), "{err}");
        let err = set_campaign_start_date(&mut conn, &id, Some(&start.to_string()), "agent");
        assert!(err.is_ok(), "same date is a no-op, not an error");
        let err = set_campaign_start_date(&mut conn, &id, None, "mcp").unwrap_err();
        assert!(err.to_string().contains("clear"), "{err}");

        let later = start + Duration::days(3);
        let detail = set_campaign_start_date(&mut conn, &id, Some(&later.to_string()), "mcp").unwrap();
        assert_eq!(detail.summary.start_date.as_deref(), Some(later.to_string().as_str()));
        assert_eq!(detail.summary.status, "approved", "pushing later needs no re-approval");
        let expires_before = detail.summary.latest_approval.unwrap().expires_at;

        // The approval runs to start + 14 days; an agent can't push past it.
        let too_far = (start + Duration::days(20)).to_string();
        let err = set_campaign_start_date(&mut conn, &id, Some(&too_far), "mcp").unwrap_err();
        assert!(err.to_string().contains("expires"), "{err}");
        let unchanged = get_campaign_summary(&conn, &id).unwrap().unwrap();
        assert_eq!(unchanged.latest_approval.unwrap().expires_at, expires_before, "agents never move expiry");
    }

    #[test]
    fn people_may_move_or_clear_an_approved_start_date_without_renewing_the_approval() {
        let mut conn = setup_db();
        let (id, start) = approved_with_start(&mut conn, 10);
        let approved_at =
            parse_utc(&load_latest_approval(&conn, &id).unwrap().unwrap().created_at).unwrap();

        let far = start + Duration::days(30);
        let moved = set_campaign_start_date(&mut conn, &id, Some(&far.to_string()), "desktop").unwrap();
        let exp = parse_utc(&moved.summary.latest_approval.unwrap().expires_at).unwrap();
        assert_eq!(exp, start_opens_utc(far, 8) + Duration::days(14), "re-anchored to the new date");

        let cleared = set_campaign_start_date(&mut conn, &id, None, "remote").unwrap();
        assert_eq!(cleared.summary.start_date, None);
        assert!(!cleared.summary.scheduled);
        let exp = parse_utc(&cleared.summary.latest_approval.unwrap().expires_at).unwrap();
        assert_eq!(exp, approved_at + Duration::days(14), "clearing never renews the approval");

        let events: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM campaign_events
                 WHERE campaign_id = ?1 AND event_type = 'campaign_start_date_changed'",
                params![id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(events, 2);
    }

    #[test]
    fn start_date_rules_for_drafts_past_dates_and_started_campaigns() {
        let mut conn = setup_db();
        let id = draft_with_recipients(&conn);
        let today = Local::now().date_naive();

        let set = set_campaign_start_date(&mut conn, &id, Some(&(today + Duration::days(4)).to_string()), "mcp")
            .unwrap();
        assert!(!set.summary.scheduled, "a draft is planned, not scheduled");
        set_campaign_start_date(&mut conn, &id, None, "mcp").expect("agents may clear a draft's date");

        let past = (today - Duration::days(1)).to_string();
        assert!(set_campaign_start_date(&mut conn, &id, Some(&past), "desktop").is_err());
        let mut cfg = sample_create("acc1");
        cfg.start_date = Some(past);
        assert!(create_campaign(&conn, cfg, "mcp").is_err(), "create refuses a past date too");

        insert_send_row(&conn, &id, "sent");
        let err = set_campaign_start_date(&mut conn, &id, Some(&today.to_string()), "desktop").unwrap_err();
        assert!(err.to_string().contains("already started"), "{err}");
    }
    #[test]
    fn experiment_requires_fresh_approval_and_claim_matches_sample() {
        let mut conn = setup_db();
        let mut cfg = sample_create("acc1");
        cfg.window_days = Some("1,2,3,4,5,6,7".into());
        cfg.window_start_hour = Some(0);
        cfg.window_end_hour = Some(24);
        cfg.daily_cap = Some(1);
        cfg.approval_ttl_days = Some(1);
        let c = create_campaign(&conn, cfg, "desktop").unwrap();
        let id = &c.summary.id;
        add_recipients(&conn,id,&[rec("a@school.example","A","North"),rec("b@school.example","B","North")],"desktop").unwrap();
        let d = get_campaign_detail(&conn,id).unwrap().unwrap();
        let plan = studio::Plan {campaign_id:id.clone(),sender_name:"Sam T".into(),
            assignments:d.recipients.iter().enumerate().map(|(i,r)|(r.id,studio::Arm{
                variant:format!("Test {i}"),timezone:"America/Chicago".into(),district:Some("North".into()),
                subject:format!("Topic {i}"),opener:format!("Personal {i}"),followup:format!("Activity {i}"),
            })).collect()};
        let now=Utc::now();
        let offset=FixedOffset::east_opt(0).unwrap();
        approve_campaign(&mut conn,id,&d.steps_sha256,&d.list_sha256,"desktop").unwrap();
        let mut bad=plan.clone();
        bad.assignments.values_mut().next().unwrap().timezone="fake".into();
        assert!(studio::stage(&mut conn,bad,&d.steps_sha256,&d.list_sha256).is_err());
        studio::stage(&mut conn,plan,&d.steps_sha256,&d.list_sha256).unwrap();
        assert!(claim_next_send(&mut conn,now,offset).unwrap().0.is_none());
        assert!(approve_campaign(&mut conn,id,&d.steps_sha256,&d.list_sha256,"desktop").is_err());
        let p=preview_campaign(&conn,id,1,None).unwrap();
        assert_eq!(p.samples.len(),2);
        assert_eq!(p.forecast.remaining,4);
        assert!(p.forecast.before_expiry<4);
        assert!(p.forecast.finish.is_some());
        approve_campaign(&mut conn,id,&p.steps_sha256,&p.list_sha256,"desktop").unwrap();
        let claim=claim_next_send(&mut conn,now,offset).unwrap().0.unwrap();
        assert_eq!(claim.rendered_subject,"Topic 0");
        assert_eq!(claim.sender_display_name.as_deref(),Some("Sam T"));
        assert_eq!(claim.rendered_body_plain,p.samples[0].steps[0].body_plain);
        complete_claimed_send_at(&mut conn,claim.send_id,SendOutcome::Sent{message_id:"<abc@example.org>".into(),rendered_subject:claim.rendered_subject},now).unwrap();
        assert!(studio::record(&conn,"other",claim.recipient_id,"meeting","yes").is_err());
        studio::record(&conn,id,claim.recipient_id,"meeting","yes").unwrap();
        studio::record(&conn,id,claim.recipient_id,"meeting","yes").unwrap();
        let d=get_campaign_detail(&conn,id).unwrap().unwrap();
        assert_eq!(d.performance.variants["Test 0"]["meeting"],1);
        assert_eq!(d.performance.variants["Test 0"]["contacted"],1);
        conn.execute("UPDATE campaign_experiments SET plan=replace(plan,'Topic','Different')",[]).unwrap();
        let (result,notes)=claim_next_send(&mut conn,now+Duration::minutes(5),offset).unwrap();
        assert!(result.is_none());
        assert_eq!(notes[0].reason,"fingerprint_mismatch");
    }

}
