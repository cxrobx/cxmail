//! The one way a row gets into `scheduled_emails`.
//!
//! Shared by the compose window's Schedule Send (`commands::schedule::schedule_send`)
//! and a person approving an agent's send proposal
//! (`cxmail_mcp::send_proposals`). The app's 30-second loop then fires due rows
//! through `db::scheduled::list_due` — no caller reimplements that comparison
//! (`specs/scheduled-send-reliability.md`).

use crate::email::smtp;
use cxmail_core::error::AppError;
use cxmail_db::db;
use rusqlite::Connection;
use serde::Serialize;

/// Retain the existing IPC shape. Only explicit edits replace a schedule.
#[derive(Debug, Serialize)]
pub struct ScheduleResult {
    pub id: i64,
    pub superseded: usize,
}

/// IMAP source of a compose action. A plain new message has no source.
#[derive(Debug, Clone, serde::Deserialize, Serialize)]
pub struct SourceDraft {
    pub folder: String,
    pub uid: u32,
    pub draft_id: Option<String>,
    /// Never accept a caller-supplied mailbox generation.
    #[serde(skip_deserializing)]
    pub uidvalidity: Option<u32>,
}

#[derive(Serialize)]
struct Envelope<'a> {
    #[serde(flatten)]
    email: &'a smtp::OutgoingEmail,
    delivery_message_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_draft: Option<&'a SourceDraft>,
}

pub fn snapshot(
    email: &smtp::OutgoingEmail,
    message_id: &str,
    source_draft: Option<&SourceDraft>,
) -> Result<String, AppError> {
    serde_json::to_string(&Envelope {
        email,
        delivery_message_id: message_id,
        source_draft,
    })
    .map_err(|_| AppError::General("Could not save the outgoing message".into()))
}

/// Check the envelope on the trusted side for compose, scheduled mail and
/// proposal approval. Header folding is the MIME builder's responsibility.
pub fn validate(email: &smtp::OutgoingEmail) -> Result<(), AppError> {
    // Only CXMail's explicit unresolved decisions are blocking. Ignore
    // examples in quoted history and signatures, as the composer does.
    let prose = if email.html_body.trim().is_empty() {
        email
            .plain_body
            .as_deref()
            .unwrap_or_default()
            .split("\n>")
            .next()
            .unwrap_or_default()
            .to_owned()
    } else {
        let (authored, _) = super::parser::draft_html_parts(&email.html_body);
        super::parser::html_to_plain_text(authored)
    };
    let prose = prose
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if [
        "[confirm availability]",
        "[confirm decision]",
        "[confirm next steps]",
    ]
    .iter()
    .any(|slot| prose.contains(slot))
    {
        return Err(AppError::General(
            "Resolve the confirmation placeholder before sending.".into(),
        ));
    }
    let unsafe_header = |s: &str| s.contains(['\r', '\n', '\0']);
    let invalid_address = |s: &str| s != s.trim() || !cxmail_core::campaigns::is_valid_email(s);
    if email.to.is_empty()
        || invalid_address(&email.from_email)
        || email
            .to
            .iter()
            .chain(&email.cc)
            .chain(&email.bcc)
            .any(|r| invalid_address(&r.email) || r.name.as_deref().is_some_and(unsafe_header))
    {
        return Err(AppError::General(
            "Check the sender and recipient addresses.".into(),
        ));
    }
    if unsafe_header(&email.subject)
        || [
            &email.from_name,
            &email.in_reply_to,
            &email.references,
            &email.list_unsubscribe,
        ]
        .iter()
        .any(|h| h.as_deref().is_some_and(unsafe_header))
        || email
            .attachments
            .iter()
            .any(|a| unsafe_header(&a.filename) || unsafe_header(&a.content_type))
    {
        return Err(AppError::General(
            "A mail header contains an invalid line break.".into(),
        ));
    }
    Ok(())
}

/// Resolve the sender and freeze the approved payload. Never infer an edit
/// from a subject line, even when every recipient matches.
pub fn schedule_outgoing(
    conn: &Connection,
    account_id: &str,
    email: smtp::OutgoingEmail,
    send_at: &str,
    source_draft: Option<&SourceDraft>,
) -> Result<ScheduleResult, AppError> {
    // Resolve the From now, while the user is here to be told — the fire-time
    // worker deliberately sends what was already approved rather than
    // re-validating, so an alias deleted after scheduling cannot turn an
    // approved send into a silent failure.
    let mut email = email;
    let account = db::accounts::get_by_id(conn, account_id)?
        .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;
    let from = db::identities::resolve_for_account(
        conn,
        &account.id,
        &account.email,
        account.display_name.as_deref(),
        Some(email.from_email.as_str()),
    )?;
    email.from_email = from.email.clone();
    if let Some(name) = from.display_name {
        email.from_name = Some(name);
    }

    validate(&email)?;
    let message_id = format!("<{}@cxmail.app>", uuid::Uuid::new_v4());
    let email_json = snapshot(&email, &message_id, source_draft)?;
    let id = db::scheduled::insert(conn, account_id, &email_json, send_at)?;
    Ok(ScheduleResult { id, superseded: 0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::email::smtp::{EmailRecipient, OutgoingEmail};

    fn email(to: &[&str], subject: &str) -> OutgoingEmail {
        OutgoingEmail {
            from_email: "me@example.com".into(),
            from_name: None,
            to: to
                .iter()
                .map(|e| EmailRecipient {
                    name: None,
                    email: (*e).into(),
                })
                .collect(),
            cc: vec![],
            bcc: vec![],
            subject: subject.into(),
            html_body: String::new(),
            plain_body: None,
            in_reply_to: None,
            references: None,
            track_opens: None,
            attachments: vec![],
            list_unsubscribe: None,
        }
    }

    #[test]
    fn unresolved_decisions_only_block_authored_text() {
        let mut outgoing = email(&["to@example.org"], "Update");
        outgoing.html_body = "<p>[Confirm <b>decision</b>]</p>".into();
        assert!(validate(&outgoing).is_err());
        outgoing.html_body = "<p>OK</p><blockquote>[confirm next steps]</blockquote>".into();
        assert!(validate(&outgoing).is_ok());
        outgoing.html_body.clear();
        outgoing.plain_body = Some("[confirm availability]".into());
        assert!(validate(&outgoing).is_err());
    }

    #[test]
    fn every_recipient_and_header_is_checked() {
        let mut outgoing = email(&["to@example.org"], "Update");
        assert!(validate(&outgoing).is_ok());
        outgoing.bcc.push(EmailRecipient {
            name: None,
            email: "invalid".into(),
        });
        assert!(validate(&outgoing).is_err());
        outgoing.bcc.clear();
        outgoing.subject = "Update\r\nBcc: extra@example.org".into();
        assert!(validate(&outgoing).is_err());
    }

    #[test]
    fn delivery_id_survives_without_changing_outgoing_headers() {
        let outgoing = email(&["to@example.org"], "Update");
        let saved = snapshot(&outgoing, "<id@cxmail.app>", None).unwrap();
        let restored: OutgoingEmail = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.to[0].email, "to@example.org");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&saved).unwrap()["delivery_message_id"],
            "<id@cxmail.app>"
        );
    }
}
