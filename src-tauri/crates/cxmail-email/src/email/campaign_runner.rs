//! Background campaign runner and inbox stop-rule scanner.
//!
//! Designed to run inside the always-on signed `cxmail-mcp --http` LaunchAgent
//! (and as a safe concurrent fallback inside the desktop app), without
//! requiring the desktop window to be open. All state transitions go through
//! SQLite `BEGIN IMMEDIATE` transactions so multiple tickers cannot double-send.

use crate::db::{accounts, campaigns};
use crate::email::smtp;
use crate::error::AppError;
use chrono::{DateTime, FixedOffset, Local, Timelike, Utc};
use cxmail_core::campaigns::{
    classify_dsn_bounce, extract_message_ids, is_unsubscribe_reply, normalize_email,
    normalize_message_id, DsnClassification,
};
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;

/// Stale `sending` rows older than 5 minutes are presumed interrupted mid-send
/// and marked `unknown` — never retried.
pub const STALE_SENDING_SECS: i64 = 300;

/// Notification events surfaced by the runner for macOS notifications / logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerNotification {
    pub title: String,
    pub body: String,
    pub kind: String,
    pub campaign_id: Option<String>,
}

/// Transport error distinguishing unambiguous pre-wire failures from ambiguous
/// SMTP wire failures (which must transition to `unknown` and never be retried).
#[derive(Debug, Clone)]
pub enum TransportError {
    PreSend(String),
    Ambiguous(String),
}

/// Pluggable SMTP transport for campaign delivery.
/// Production uses [`LiveSmtpTransport`] (Bcc-safe `smtp::send_email_with_message_id`);
/// tests inject a real local TCP SMTP sink.
pub trait CampaignTransport: Send + Sync {
    fn send_message<'a>(
        &'a self,
        account: &'a accounts::Account,
        email: &'a smtp::OutgoingEmail,
    ) -> Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>>;
}

pub struct LiveSmtpTransport;

impl CampaignTransport for LiveSmtpTransport {
    fn send_message<'a>(
        &'a self,
        account: &'a accounts::Account,
        email: &'a smtp::OutgoingEmail,
    ) -> Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>> {
        Box::pin(async move {
            match smtp::send_email_with_message_id(account, email, None).await {
                Ok(msg_id) => Ok(msg_id),
                Err(AppError::AuthFailed(m)) | Err(AppError::ReauthRequired(m)) => {
                    Err(TransportError::PreSend(m))
                }
                Err(e) => Err(TransportError::Ambiguous(e.to_string())),
            }
        })
    }
}

/// Summary of one runner tick.
#[derive(Debug, Clone, Default)]
pub struct TickReport {
    pub reaped_stale: usize,
    pub replies_detected: usize,
    pub bounces_detected: usize,
    pub unsubscribes_detected: usize,
    pub sent_message_id: Option<String>,
    pub sent_to: Option<String>,
    pub notifications: Vec<RunnerNotification>,
}

/// Convert a claimed send into a strictly single-recipient, no-Cc, no-Bcc,
/// no-attachment `OutgoingEmail` with `List-Unsubscribe` header and follow-up
/// threading headers.
pub fn build_outgoing_email(claimed: &campaigns::ClaimedSend) -> smtp::OutgoingEmail {
    let references = if claimed.references.is_empty() {
        None
    } else {
        Some(claimed.references.join(" "))
    };
    smtp::OutgoingEmail {
        from_email: claimed.sender_email.clone(),
        from_name: claimed.sender_display_name.clone(),
        to: vec![smtp::EmailRecipient {
            name: None,
            email: claimed.recipient_email.clone(),
        }],
        cc: vec![],
        bcc: vec![],
        subject: claimed.rendered_subject.clone(),
        html_body: claimed.rendered_body_html.clone().unwrap_or_default(),
        plain_body: Some(claimed.rendered_body_plain.clone()),
        in_reply_to: claimed.in_reply_to.clone(),
        references,
        track_opens: Some(false),
        attachments: vec![],
        list_unsubscribe: Some(claimed.list_unsubscribe.clone()),
    }
}

/// Scan synced inbound mail in `cxmail.db` for stop rules:
/// 1. Direct or threaded replies -> recipient `replied`
/// 2. Unsubscribe replies ("unsubscribe" / "remove me") -> recipient `unsubscribed` + global suppression
/// 3. DSN / bounces -> recipient `bounced`; hard bounce -> global suppression
/// 4. Rate thresholds (>5% bounce after >=20 sends or 3 in a row; >3% unsub after >=20 sends) -> pause + notify
pub fn scan_stop_rules(conn: &Connection) -> Result<StopRuleScanResult, AppError> {
    let mut res = StopRuleScanResult::default();

    // Bail cleanly on minimal test DBs without `messages`.
    let has_messages: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='messages')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if !has_messages {
        return Ok(res);
    }

    // Load all sent campaign messages for campaigns that could receive replies/bounces.
    #[derive(Clone)]
    struct SentTarget {
        campaign_id: String,
        account_id: String,
        sender_email: String,
        recipient_id: i64,
        recipient_email: String,
        recipient_status: String,
        first_sent_at: String,
    }

    let mut by_msg_id: HashMap<String, SentTarget> = HashMap::new();
    let mut by_account_and_email: HashMap<(String, String), Vec<SentTarget>> = HashMap::new();
    let mut account_ids: HashSet<String> = HashSet::new();
    let mut active_campaigns: HashSet<String> = HashSet::new();
    let mut earliest_send: Option<String> = None;

    {
        let mut stmt = conn.prepare(
            "SELECT s.campaign_id, c.account_id, a.email, c.status,
                    s.recipient_id, r.email, r.status,
                    s.message_id, COALESCE(s.sent_at, s.created_at)
             FROM campaign_sends s
             JOIN campaigns c ON c.id = s.campaign_id
             JOIN accounts a ON a.id = c.account_id
             JOIN campaign_recipients r ON r.id = s.recipient_id
             WHERE s.status = 'sent'
               AND c.status IN ('approved', 'sending', 'paused', 'completed')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, String>(8)?,
            ))
        })?;
        for row in rows {
            let (
                campaign_id,
                account_id,
                sender_email,
                campaign_status,
                recipient_id,
                recipient_email,
                recipient_status,
                message_id,
                sent_at,
            ) = row?;

            account_ids.insert(account_id.clone());
            if matches!(campaign_status.as_str(), "approved" | "sending") {
                active_campaigns.insert(campaign_id.clone());
            }
            if earliest_send
                .as_deref()
                .map(|cur| sent_at.as_str() < cur)
                .unwrap_or(true)
            {
                earliest_send = Some(sent_at.clone());
            }

            let target = SentTarget {
                campaign_id,
                account_id: account_id.clone(),
                sender_email: normalize_email(&sender_email),
                recipient_id,
                recipient_email: normalize_email(&recipient_email),
                recipient_status,
                first_sent_at: sent_at,
            };

            if let Some(mid) = message_id {
                let norm_mid = normalize_message_id(&mid);
                if !norm_mid.is_empty() {
                    by_msg_id.insert(norm_mid, target.clone());
                }
            }

            let entry = by_account_and_email
                .entry((account_id, target.recipient_email.clone()))
                .or_default();
            if let Some(existing) = entry
                .iter_mut()
                .find(|t| t.campaign_id == target.campaign_id && t.recipient_id == target.recipient_id)
            {
                if target.first_sent_at < existing.first_sent_at {
                    existing.first_sent_at = target.first_sent_at;
                }
            } else {
                entry.push(target);
            }
        }
    }

    if account_ids.is_empty() {
        return Ok(res);
    }

    let has_message_headers: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='message_headers')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    let has_message_bodies: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='message_bodies')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);

    // Check inbound messages across all accounts that have sent campaign mail.
    for acct_id in &account_ids {
        // Determine non-inbound folders (Sent / Drafts / Trash) to exclude.
        let excluded_folders: HashSet<String> = conn
            .prepare(
                "SELECT name FROM folders
                 WHERE account_id = ?1
                   AND (folder_type IN ('sent', 'drafts', 'trash')
                        OR lower(name) LIKE '%sent%'
                        OR lower(name) LIKE '%draft%')",
            )
            .ok()
            .and_then(|mut st| {
                st.query_map(params![acct_id], |r| r.get::<_, String>(0))
                    .ok()
                    .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();

        let cutoff_iso = earliest_send
            .as_deref()
            .and_then(campaigns::parse_utc)
            .map(|dt| (dt - chrono::Duration::days(1)).to_rfc3339())
            .unwrap_or_else(|| "1970-01-01T00:00:00Z".into());

        let mut m_stmt = conn.prepare(
            "SELECT folder_name, uid, from_email, subject, date, in_reply_to, thread_root_id, snippet
             FROM messages
             WHERE account_id = ?1 AND date >= ?2
             ORDER BY date ASC",
        )?;
        let msgs: Vec<(
            String,
            u32,
            Option<String>,
            Option<String>,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        )> = m_stmt
            .query_map(params![acct_id, cutoff_iso], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? as u32,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            })?
            .collect::<Result<_, _>>()?;

        for (folder, uid, from_email, subject, date, in_reply_to, thread_root_id, snippet) in msgs
        {
            if excluded_folders.contains(&folder) {
                continue;
            }
            let from_norm = from_email
                .as_deref()
                .map(normalize_email)
                .unwrap_or_default();

            let plain_body: Option<String> = if has_message_bodies {
                conn.query_row(
                    "SELECT plain_text FROM message_bodies
                     WHERE account_id = ?1 AND folder_name = ?2 AND uid = ?3",
                    params![acct_id, folder, uid as i64],
                    |r| r.get::<_, Option<String>>(0),
                )
                .ok()
                .flatten()
            } else {
                None
            };
            let body_or_snippet = plain_body.as_deref().or(snippet.as_deref());

            let headers_raw: Option<String> = if has_message_headers {
                conn.prepare(
                    "SELECT name, value FROM message_headers
                     WHERE account_id = ?1 AND folder_name = ?2 AND uid = ?3",
                )
                .ok()
                .and_then(|mut st| {
                    let lines: Vec<String> = st
                        .query_map(params![acct_id, folder, uid as i64], |r| {
                            Ok(format!(
                                "{}: {}",
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?
                            ))
                        })
                        .ok()?
                        .flatten()
                        .collect();
                    if lines.is_empty() {
                        None
                    } else {
                        Some(lines.join("\n"))
                    }
                })
            } else {
                None
            };

            // 1. Check DSN / Bounce first.
            let dsn = classify_dsn_bounce(
                from_email.as_deref(),
                subject.as_deref(),
                headers_raw.as_deref(),
                body_or_snippet,
            );
            if dsn != DsnClassification::None {
                let mut matched_targets: Vec<SentTarget> = Vec::new();
                // Match via Message-IDs in In-Reply-To, headers, or body.
                let mut ref_ids = Vec::new();
                if let Some(irt) = in_reply_to.as_deref() {
                    let norm = normalize_message_id(irt);
                    if !norm.is_empty() {
                        ref_ids.push(norm);
                    }
                }
                if let Some(h) = headers_raw.as_deref() {
                    ref_ids.extend(extract_message_ids(h));
                }
                if let Some(b) = body_or_snippet {
                    ref_ids.extend(extract_message_ids(b));
                }
                for mid in ref_ids {
                    if let Some(t) = by_msg_id.get(&mid) {
                        if t.account_id == *acct_id {
                            matched_targets.push(t.clone());
                        }
                    }
                }

                // Fallback: match recipient address mentioned in DSN body/headers.
                if matched_targets.is_empty() {
                    let haystack = format!(
                        "{}\n{}\n{}",
                        subject.as_deref().unwrap_or(""),
                        headers_raw.as_deref().unwrap_or(""),
                        body_or_snippet.unwrap_or("")
                    )
                    .to_ascii_lowercase();
                    for ((a_id, rec_email), targets) in &by_account_and_email {
                        if a_id == acct_id && haystack.contains(rec_email.as_str()) {
                            for t in targets {
                                if date >= t.first_sent_at {
                                    matched_targets.push(t.clone());
                                }
                            }
                        }
                    }
                }

                let hard = dsn == DsnClassification::HardBounce;
                for target in matched_targets {
                    if matches!(target.recipient_status.as_str(), "bounced" | "unsubscribed") {
                        continue;
                    }
                    if campaigns::mark_recipient_bounced(
                        conn,
                        &target.campaign_id,
                        target.recipient_id,
                        &target.recipient_email,
                        hard,
                        subject.as_deref().unwrap_or("DSN bounce"),
                    )? {
                        res.bounces_detected += 1;
                    }
                }
                continue;
            }

            // 2. Match inbound replies (by In-Reply-To / References OR From address after first send).
            let mut reply_targets: Vec<SentTarget> = Vec::new();
            let mut seen_pair: HashSet<(String, i64)> = HashSet::new();

            // 2a. Header-based match (In-Reply-To / References).
            let mut ref_ids = Vec::new();
            if let Some(irt) = in_reply_to.as_deref() {
                let norm = normalize_message_id(irt);
                if !norm.is_empty() {
                    ref_ids.push(norm);
                }
            }
            if let Some(h) = headers_raw.as_deref() {
                for line in h.lines() {
                    let lower = line.to_ascii_lowercase();
                    if lower.starts_with("in-reply-to:") || lower.starts_with("references:") {
                        ref_ids.extend(extract_message_ids(line));
                    }
                }
            }
            for mid in ref_ids {
                if let Some(t) = by_msg_id.get(&mid) {
                    if t.account_id == *acct_id
                        && from_norm != t.sender_email
                        && seen_pair.insert((t.campaign_id.clone(), t.recipient_id))
                    {
                        reply_targets.push(t.clone());
                    }
                }
            }

            // 2b. Address-based match: any inbound message from recipient after first send.
            if let Some(targets) = by_account_and_email.get(&(acct_id.clone(), from_norm.clone())) {
                for t in targets {
                    if from_norm != t.sender_email
                        && date >= t.first_sent_at
                        && seen_pair.insert((t.campaign_id.clone(), t.recipient_id))
                    {
                        reply_targets.push(t.clone());
                    }
                }
            }

            if reply_targets.is_empty() {
                continue;
            }

            let is_unsub = is_unsubscribe_reply(subject.as_deref(), body_or_snippet);
            for target in reply_targets {
                if is_unsub {
                    if campaigns::mark_recipient_unsubscribed(
                        conn,
                        &target.campaign_id,
                        target.recipient_id,
                        &target.recipient_email,
                        acct_id,
                        &folder,
                        uid,
                        thread_root_id.as_deref(),
                    )? {
                        res.unsubscribes_detected += 1;
                    }
                } else if campaigns::mark_recipient_replied(
                    conn,
                    &target.campaign_id,
                    target.recipient_id,
                    acct_id,
                    &folder,
                    uid,
                    thread_root_id.as_deref(),
                )? {
                    res.replies_detected += 1;
                }
            }
        }
    }

    // 3. Evaluate campaign-level rate stop rules for active campaigns.
    for campaign_id in active_campaigns {
        if let Some((name, reason)) = campaigns::check_and_apply_rate_stop_rules(conn, &campaign_id)?
        {
            res.notifications.push(RunnerNotification {
                title: format!("Campaign paused: {name}"),
                body: format!("Paused automatically by stop rule ({reason})."),
                kind: reason,
                campaign_id: Some(campaign_id),
            });
        }
    }

    Ok(res)
}

#[derive(Debug, Default)]
pub struct StopRuleScanResult {
    pub replies_detected: usize,
    pub bounces_detected: usize,
    pub unsubscribes_detected: usize,
    pub notifications: Vec<RunnerNotification>,
}

/// Run one full tick of the campaign runner:
/// 1. Reap stale `sending` rows -> `unknown` (never retried).
/// 2. Scan synced mail for replies, bounces, unsubscribes, and rate thresholds.
/// 3. Claim at most one due send atomically (`pending -> sending`).
/// 4. Deliver via `transport` and finalize (`sent` / `failed` / `unknown`).
/// 5. Emit daily digest notification once per day after 18:00 local time if active.
pub async fn run_tick<T: CampaignTransport>(
    conn: &mut Connection,
    transport: &T,
    now_utc: DateTime<Utc>,
    local_offset: FixedOffset,
) -> Result<TickReport, AppError> {
    let mut report = TickReport::default();

    // 1. Reap stale in-flight sends.
    let stale = campaigns::reap_stale_sending_rows(conn, STALE_SENDING_SECS)?;
    report.reaped_stale = stale.len();

    // 2. Stop-rule scan against synced inbox.
    let scan = scan_stop_rules(conn)?;
    report.replies_detected = scan.replies_detected;
    report.bounces_detected = scan.bounces_detected;
    report.unsubscribes_detected = scan.unsubscribes_detected;
    report.notifications.extend(scan.notifications);

    // 3. Claim next due send.
    let (claimed_opt, claim_notices) = campaigns::claim_next_send(conn, now_utc, local_offset)?;
    for notice in claim_notices {
        let (title, body) = match notice.reason.as_str() {
            "completed" => (
                format!("Campaign completed: {}", notice.campaign_name),
                "All eligible recipients have finished or stopped.".into(),
            ),
            "approval_expired" => (
                format!("Campaign paused: {}", notice.campaign_name),
                "Approval expired. Re-approve in CXMail to continue.".into(),
            ),
            "fingerprint_mismatch" => (
                format!("Campaign paused: {}", notice.campaign_name),
                "Content or recipient list changed since approval. Re-approve to continue.".into(),
            ),
            other => (
                format!("Campaign paused: {}", notice.campaign_name),
                format!("Paused automatically ({other})."),
            ),
        };
        report.notifications.push(RunnerNotification {
            title,
            body,
            kind: notice.reason,
            campaign_id: Some(notice.campaign_id),
        });
    }

    // 4. Deliver the claimed message if any.
    if let Some(claimed) = claimed_opt {
        let account = accounts::get_by_id(conn, &claimed.account_id)?
            .ok_or_else(|| AppError::General("sender account missing during send".into()))?;
        let outgoing = build_outgoing_email(&claimed);
        let outcome = match transport.send_message(&account, &outgoing).await {
            Ok(msg_id) => {
                report.sent_message_id = Some(msg_id.clone());
                report.sent_to = Some(claimed.recipient_email.clone());
                campaigns::SendOutcome::Sent {
                    message_id: msg_id,
                    rendered_subject: claimed.rendered_subject.clone(),
                }
            }
            Err(TransportError::PreSend(err)) => campaigns::SendOutcome::FailedPreSend(err),
            Err(TransportError::Ambiguous(err)) => campaigns::SendOutcome::Unknown(err),
        };

        if let Some(completed_name) =
            campaigns::complete_claimed_send_at(conn, claimed.send_id, outcome, now_utc)?
        {
            report.notifications.push(RunnerNotification {
                title: format!("Campaign completed: {completed_name}"),
                body: "All eligible recipients have finished.".into(),
                kind: "completed".into(),
                campaign_id: Some(claimed.campaign_id),
            });
        }
    }

    // 5. Daily digest (once per local calendar day, at or after 18:00 local).
    let now_local = now_utc.with_timezone(&local_offset);
    if now_local.hour() >= 18 {
        let today = now_local.format("%Y-%m-%d").to_string();
        let last_digest = campaigns::get_setting(conn, campaigns::SETTING_DAILY_DIGEST_LAST_DATE)?;
        if last_digest.as_deref() != Some(today.as_str()) {
            let day_start = campaigns::local_day_start_utc(now_local).to_rfc3339();
            let stats = campaigns::daily_digest_stats(conn, &day_start)?;
            if stats.sent_today + stats.replies_today + stats.bounces_today > 0 {
                campaigns::set_setting(conn, campaigns::SETTING_DAILY_DIGEST_LAST_DATE, &today)?;
                report.notifications.push(RunnerNotification {
                    title: "CXMail Campaigns daily digest".into(),
                    body: format!(
                        "{} sent · {} replies · {} bounces",
                        stats.sent_today, stats.replies_today, stats.bounces_today
                    ),
                    kind: "daily_digest".into(),
                    campaign_id: None,
                });
            }
        }
    }

    Ok(report)
}

/// Convenience helper opening a fresh SQLite connection for one runner tick.
/// Used by the always-on `cxmail-mcp --http` background loop so it doesn't hold
/// a long-lived lock on `cxmail.db`.
pub async fn run_tick_on_db_path<T: CampaignTransport>(
    db_path: &std::path::Path,
    transport: &T,
) -> Result<TickReport, AppError> {
    let mut conn = Connection::open(db_path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let now_utc = Utc::now();
    let local_offset = *Local::now().fixed_offset().offset();
    run_tick(&mut conn, transport, now_utc, local_offset).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{campaigns::*, schema};
    use chrono::{Duration, TimeZone};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream};

    #[derive(Debug, Clone)]
    struct CapturedSmtpMessage {
        mail_from: String,
        rcpt_tos: Vec<String>,
        raw_data: String,
    }

    /// Real local TCP SMTP sink that speaks RFC 5321 (`220`, `EHLO`, `MAIL FROM`,
    /// `RCPT TO`, `DATA`, `QUIT`) and records every delivered message verbatim.
    struct LocalSmtpSink {
        addr: std::net::SocketAddr,
        captured: Arc<Mutex<Vec<CapturedSmtpMessage>>>,
    }

    impl LocalSmtpSink {
        async fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let captured = Arc::new(Mutex::new(Vec::new()));
            let captured_bg = captured.clone();

            tokio::spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    let cap = captured_bg.clone();
                    tokio::spawn(async move {
                        let (r, mut w) = socket.into_split();
                        let mut reader = BufReader::new(r);
                        let _ = w.write_all(b"220 local-sink.example ESMTP\r\n").await;

                        let mut mail_from = String::new();
                        let mut rcpt_tos = Vec::new();
                        let mut line = String::new();
                        loop {
                            line.clear();
                            let n = reader.read_line(&mut line).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            let cmd = line.trim();
                            let upper = cmd.to_ascii_uppercase();
                            if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                                let _ = w.write_all(b"250-local-sink.example\r\n250 OK\r\n").await;
                            } else if upper.starts_with("MAIL FROM:") {
                                mail_from = cmd[10..].trim().to_string();
                                let _ = w.write_all(b"250 OK\r\n").await;
                            } else if upper.starts_with("RCPT TO:") {
                                rcpt_tos.push(cmd[8..].trim().to_string());
                                let _ = w.write_all(b"250 OK\r\n").await;
                            } else if upper == "DATA" {
                                let _ = w.write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n").await;
                                let mut data = String::new();
                                loop {
                                    let mut dl = String::new();
                                    let dn = reader.read_line(&mut dl).await.unwrap_or(0);
                                    if dn == 0 || dl == ".\r\n" || dl == ".\n" {
                                        break;
                                    }
                                    data.push_str(&dl);
                                }
                                cap.lock().unwrap().push(CapturedSmtpMessage {
                                    mail_from: mail_from.clone(),
                                    rcpt_tos: rcpt_tos.clone(),
                                    raw_data: data,
                                });
                                mail_from.clear();
                                rcpt_tos.clear();
                                let _ = w.write_all(b"250 2.0.0 Queued\r\n").await;
                            } else if upper == "QUIT" {
                                let _ = w.write_all(b"221 Bye\r\n").await;
                                break;
                            } else {
                                let _ = w.write_all(b"250 OK\r\n").await;
                            }
                        }
                    });
                }
            });

            Self { addr, captured }
        }

        fn messages(&self) -> Vec<CapturedSmtpMessage> {
            self.captured.lock().unwrap().clone()
        }
    }

    struct LocalSmtpTransport {
        addr: std::net::SocketAddr,
    }

    impl CampaignTransport for LocalSmtpTransport {
        fn send_message<'a>(
            &'a self,
            _account: &'a accounts::Account,
            email: &'a smtp::OutgoingEmail,
        ) -> Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>> {
            let addr = self.addr;
            Box::pin(async move {
                let (msg_id, wire) = smtp::build_outgoing_wire_message(email, None)
                    .map_err(|e| TransportError::PreSend(e.to_string()))?;
                let rcpts: Vec<String> = smtp::envelope_rcpts(email)
                    .into_iter()
                    .map(String::from)
                    .collect();
                let stream = TcpStream::connect(addr)
                    .await
                    .map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                let (r, mut w) = stream.into_split();
                let mut reader = BufReader::new(r);
                let mut resp = String::new();
                reader.read_line(&mut resp).await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;

                w.write_all(b"EHLO cxmail-test\r\n").await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                loop {
                    resp.clear();
                    reader.read_line(&mut resp).await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                    if resp.starts_with("250 ") {
                        break;
                    }
                }
                w.write_all(format!("MAIL FROM:<{}>\r\n", email.from_email).as_bytes())
                    .await
                    .map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                resp.clear();
                reader.read_line(&mut resp).await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;

                for rcpt in &rcpts {
                    w.write_all(format!("RCPT TO:<{rcpt}>\r\n").as_bytes())
                        .await
                        .map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                    resp.clear();
                    reader.read_line(&mut resp).await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                }
                w.write_all(b"DATA\r\n").await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                resp.clear();
                reader.read_line(&mut resp).await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;

                w.write_all(&wire).await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                w.write_all(b"\r\n.\r\n").await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                resp.clear();
                reader.read_line(&mut resp).await.map_err(|e| TransportError::Ambiguous(e.to_string()))?;
                if !resp.starts_with("250") {
                    return Err(TransportError::Ambiguous(format!("SMTP DATA rejected: {resp}")));
                }
                let _ = w.write_all(b"QUIT\r\n").await;
                Ok(msg_id)
            })
        }
    }

    fn setup_e2e_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        schema::initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts (id, email, display_name, provider, imap_host, smtp_host, campaign_sender)
             VALUES ('acc1', 'sam@try.northwind.example', 'Sam Carter', 'gmail', 'imap.gmail.com', 'smtp.gmail.com', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO identities (account_id, email, display_name, signature_html, is_default)
             VALUES ('acc1', 'sam@try.northwind.example', 'Sam Carter', 'Best,\nSam', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO folders (account_id, name, folder_type) VALUES ('acc1', 'INBOX', 'inbox')",
            [],
        )
        .unwrap();
        set_postal_address(&conn, "500 Congress Ave, Austin, TX 78701").unwrap();
        conn
    }

    fn rec(email: &str, first: &str) -> RecipientInput {
        let mut slots = BTreeMap::new();
        slots.insert("first_name".into(), first.into());
        RecipientInput {
            email: email.into(),
            slots,
        }
    }

    /// Full end-to-end test against a real local TCP SMTP sink:
    /// approval -> step 1 sends -> reply-stop -> unsubscribe -> step-2 threaded follow-up -> bounce-threshold pause.
    #[tokio::test]
    async fn e2e_local_smtp_sink_full_lifecycle() {
        let sink = LocalSmtpSink::start().await;
        let transport = LocalSmtpTransport { addr: sink.addr };
        let mut conn = setup_e2e_db();

        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        // Monday 2026-11-30 10:00 local
        let t0 = offset
            .with_ymd_and_hms(2026, 11, 30, 10, 0, 0)
            .unwrap()
            .with_timezone(&Utc);

        // Campaign 1: 2 steps with 60s override delay, 3 recipients (Alice replies, Bob unsubscribes, Cara gets step 2).
        let c1 = create_campaign(
            &conn,
            CreateCampaignInput {
                name: "E2E Pilot".into(),
                account_id: "acc1".into(),
                slots: vec!["first_name".into()],
                steps: vec![
                    StepInput {
                        step_order: 1,
                        subject_template: Some("Hello {{first_name}}".into()),
                        body_template: "Hi {{first_name}}, quick note.".into(),
                        delay_days: 0,
                        delay_seconds_override: None,
                    },
                    StepInput {
                        step_order: 2,
                        subject_template: None,
                        body_template: "Bumping this for {{first_name}}.".into(),
                        delay_days: 3,
                        delay_seconds_override: Some(60),
                    },
                ],
                daily_cap: Some(30),
                min_gap_seconds: Some(10),
                max_gap_seconds: Some(10),
                window_days: Some("1,2,3,4,5".into()),
                window_start_hour: Some(8),
                window_end_hour: Some(18),
                approval_ttl_days: Some(14),
                start_date: None,
            },
            "agent",
        )
        .unwrap();

        add_recipients(
            &conn,
            &c1.summary.id,
            &[
                rec("alice@acme.example", "Alice"),
                rec("bob@harbor.example", "Bob"),
                rec("cara@lumen.example", "Cara"),
            ],
            "agent",
        )
        .unwrap();

        let fp = compute_campaign_fingerprints(&conn, &c1.summary.id).unwrap();
        approve_campaign(
            &mut conn,
            &c1.summary.id,
            &fp.steps_sha256,
            &fp.list_sha256,
            "desktop",
        )
        .unwrap();

        // Send step 1 to Alice, Bob, Cara spaced by 15s each.
        let r1 = run_tick(&mut conn, &transport, t0, offset).await.unwrap();
        let alice_mid = r1.sent_message_id.clone().expect("alice step 1 sent");
        assert_eq!(r1.sent_to.as_deref(), Some("alice@acme.example"));

        let r2 = run_tick(&mut conn, &transport, t0 + Duration::seconds(15), offset)
            .await
            .unwrap();
        let bob_mid = r2.sent_message_id.clone().expect("bob step 1 sent");
        assert_eq!(r2.sent_to.as_deref(), Some("bob@harbor.example"));

        let r3 = run_tick(&mut conn, &transport, t0 + Duration::seconds(30), offset)
            .await
            .unwrap();
        let cara_mid = r3.sent_message_id.clone().expect("cara step 1 sent");
        assert_eq!(r3.sent_to.as_deref(), Some("cara@lumen.example"));

        // Inspect wire bytes delivered to SMTP sink for step 1.
        let msgs = sink.messages();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0].rcpt_tos, vec!["<alice@acme.example>"]);
        assert!(msgs[0]
            .raw_data
            .contains("List-Unsubscribe: <mailto:sam@try.northwind.example?subject=unsubscribe>"));
        assert!(msgs[0].raw_data.contains("500 Congress Ave, Austin, TX 78701"));
        assert!(msgs[0].raw_data.contains("Best,"));
        assert!(!msgs[0].raw_data.contains("\r\nCc:"));
        assert!(!msgs[0].raw_data.contains("\r\nBcc:"));

        // Simulate Alice replying and Bob sending an unsubscribe reply in synced INBOX.
        let reply_ts = (t0 + Duration::seconds(45)).to_rfc3339();
        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid, from_email, subject, date, in_reply_to, thread_root_id)
             VALUES ('acc1', 'INBOX', 101, 'alice@acme.example', 'Re: Hello Alice', ?1, ?2, 'thread-alice')",
            params![reply_ts, alice_mid],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO message_bodies (account_id, folder_name, uid, plain_text)
             VALUES ('acc1', 'INBOX', 101, 'Sounds great, happy to chat Thursday.')",
            [],
        )
        .unwrap();

        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid, from_email, subject, date, in_reply_to, thread_root_id)
             VALUES ('acc1', 'INBOX', 102, 'bob@harbor.example', 'Re: Hello Bob', ?1, ?2, 'thread-bob')",
            params![reply_ts, bob_mid],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO message_bodies (account_id, folder_name, uid, plain_text)
             VALUES ('acc1', 'INBOX', 102, 'Unsubscribe please')",
            [],
        )
        .unwrap();

        // Next tick at t0 + 100s (> 60s override delay):
        // - Alice marked replied (NO step 2!)
        // - Bob marked unsubscribed + globally suppressed (NO step 2!)
        // - Cara receives threaded step 2 (In-Reply-To + References + Re: Hello Cara) and campaign completes!
        let r4 = run_tick(&mut conn, &transport, t0 + Duration::seconds(100), offset)
            .await
            .unwrap();
        assert_eq!(r4.replies_detected, 1);
        assert_eq!(r4.unsubscribes_detected, 1);
        assert_eq!(r4.sent_to.as_deref(), Some("cara@lumen.example"));

        let msgs_after = sink.messages();
        assert_eq!(msgs_after.len(), 4, "only Cara should receive step 2");
        let step2_wire = &msgs_after[3].raw_data;
        assert!(step2_wire.contains("Subject: Re: Hello Cara"));
        assert!(
            step2_wire.contains(&format!("In-Reply-To: {cara_mid}")),
            "step 2 must thread via In-Reply-To: {step2_wire}"
        );
        assert!(
            step2_wire.contains(&format!("References: {cara_mid}")),
            "step 2 must include References"
        );

        let d1 = get_campaign_detail(&conn, &c1.summary.id).unwrap().unwrap();
        assert_eq!(d1.summary.status, "completed");
        assert!(check_suppressed(&conn, "bob@harbor.example").unwrap().is_some());
        let alice_row = d1
            .recipients
            .iter()
            .find(|r| r.email == "alice@acme.example")
            .unwrap();
        assert_eq!(alice_row.status, "replied");
        assert_eq!(alice_row.reply_message_uid, Some(101));

        // Campaign 2: 3 consecutive hard bounces -> bounce_threshold auto-pause + suppression!
        let c2 = create_campaign(
            &conn,
            CreateCampaignInput {
                name: "Bounce Threshold Test".into(),
                account_id: "acc1".into(),
                slots: vec!["first_name".into()],
                steps: vec![StepInput {
                    step_order: 1,
                    subject_template: Some("Hi {{first_name}}".into()),
                    body_template: "Test {{first_name}}".into(),
                    delay_days: 0,
                    delay_seconds_override: None,
                }],
                daily_cap: Some(30),
                min_gap_seconds: Some(10),
                max_gap_seconds: Some(10),
                window_days: Some("1,2,3,4,5".into()),
                window_start_hour: Some(8),
                window_end_hour: Some(18),
                approval_ttl_days: Some(14),
                start_date: None,
            },
            "agent",
        )
        .unwrap();
        add_recipients(
            &conn,
            &c2.summary.id,
            &[
                rec("b1@dead.example", "B1"),
                rec("b2@dead.example", "B2"),
                rec("b3@dead.example", "B3"),
                rec("b4@live.example", "B4"),
            ],
            "agent",
        )
        .unwrap();
        let fp2 = compute_campaign_fingerprints(&conn, &c2.summary.id).unwrap();
        approve_campaign(
            &mut conn,
            &c2.summary.id,
            &fp2.steps_sha256,
            &fp2.list_sha256,
            "desktop",
        )
        .unwrap();

        let mut bounce_mids = Vec::new();
        for i in 0..3i64 {
            let tick = run_tick(
                &mut conn,
                &transport,
                t0 + Duration::seconds(200 + i * 20),
                offset,
            )
            .await
            .unwrap();
            bounce_mids.push(tick.sent_message_id.unwrap());
        }

        // Inject 3 hard-bounce DSNs referencing those 3 Message-IDs.
        let dsn_ts = (t0 + Duration::seconds(280)).to_rfc3339();
        for (idx, mid) in bounce_mids.iter().enumerate() {
            let uid = 200 + idx as i64;
            conn.execute(
                "INSERT INTO messages (account_id, folder_name, uid, from_email, subject, date)
                 VALUES ('acc1', 'INBOX', ?1, 'mailer-daemon@googlemail.com', 'Delivery Status Notification (Failure)', ?2)",
                params![uid, dsn_ts],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO message_bodies (account_id, folder_name, uid, plain_text)
                 VALUES ('acc1', 'INBOX', ?1, ?2)",
                params![uid, format!("550 5.1.1 User unknown. Original-Message-ID: {mid}")],
            )
            .unwrap();
        }

        // Next tick detects 3 consecutive bounces -> pauses campaign BEFORE sending to b4!
        let r_pause = run_tick(&mut conn, &transport, t0 + Duration::seconds(300), offset)
            .await
            .unwrap();
        assert_eq!(r_pause.bounces_detected, 3);
        assert!(
            r_pause.sent_to.is_none(),
            "b4 must NOT be sent after 3 consecutive bounces"
        );
        assert!(r_pause
            .notifications
            .iter()
            .any(|n| n.kind == "bounce_threshold"));

        let d2 = get_campaign_detail(&conn, &c2.summary.id).unwrap().unwrap();
        assert_eq!(d2.summary.status, "paused");
        assert_eq!(d2.summary.pause_reason.as_deref(), Some("bounce_threshold"));
        assert!(check_suppressed(&conn, "b1@dead.example").unwrap().is_some());
        assert!(check_suppressed(&conn, "b2@dead.example").unwrap().is_some());
        assert!(check_suppressed(&conn, "b3@dead.example").unwrap().is_some());
    }
}
