//! Phone and desktop queues are separate owners. A phone cancel presents the
//! exact desktop snapshot shown to a human. A schedule never moves between queues.
use cxmail_core::error::AppError;
use cxmail_db::db::{scheduled, send_proposals::ProposalItem};
use cxmail_email::email::scheduling::SourceDraft;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    path::Path,
};

pub fn revision(row: &scheduled::ScheduledRow) -> String {
    // Same byte contract as remote/server.py::desktop_outbox.
    let mut sha = Sha256::new();
    for field in [
        &row.id.to_string(),
        &row.account_id,
        &row.send_at,
        &row.email_json,
    ] {
        sha.update(field.as_bytes());
        sha.update([0]);
    }
    format!("{:x}", sha.finalize())
}

fn cancel_reviewed(conn: &Connection, id: i64, reviewed: &str) -> Result<(), AppError> {
    let row = scheduled::get_by_id(conn, id)?
        .filter(|r| r.status == "pending" && revision(r) == reviewed)
        .ok_or_else(|| AppError::NotFound("Schedule changed. Refresh Outbox.".into()))?;
    // The conditional cancellation also compares the exact raw row, so a worker or
    // reschedule can win the race even after this review comparison.
    scheduled::cancel(conn, &row)
}

pub fn cancel(db_path: &str, id: i64, reviewed: &str) -> Result<(), AppError> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.busy_timeout(std::time::Duration::from_secs(3))?;
    cancel_reviewed(&conn, id, reviewed)
}

/// Same lock as Remote's draft_delivery_guard. Hold from the final draft fetch
/// through committing the authoritative queue rows. Never hold a SQL write
/// transaction across a network request.
pub fn ownership_guard(db_path: &str) -> Result<File, AppError> {
    let file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(format!("{db_path}.delivery-lock"))?;
    file.try_lock().map_err(|_| {
        AppError::General(
            "Another delivery is being reviewed. Check Outbox before continuing.".into(),
        )
    })?;
    Ok(file)
}

/// A missing companion installation is normal on a laptop. An unreadable
/// existing queue, in contrast, must not allow a competing approval.
pub fn companion(db_path: &str) -> Result<Option<Connection>, AppError> {
    let path = std::env::var_os("CXMAIL_SCHEDULE_DB")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            Path::new(db_path)
                .parent()?
                .parent()
                .map(|root| root.join("com.cxmail.remote").join("scheduled.sqlite"))
        });
    let Some(path) = path else { return Ok(None) };
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?))
}

/// Resolve a desktop snapshot against the mailbox generation and logical
/// pointer. A deleted revision or another writer's active claim cannot be sent.
pub fn validate_source(
    desktop: &Connection,
    phone: Option<&Connection>,
    account: &str,
    draft: &mut SourceDraft,
) -> Result<(), AppError> {
    let stale =
        || AppError::General("This draft changed. Open its latest revision before sending.".into());
    if draft.uid == 0 || draft.folder.trim().is_empty() || draft.folder.contains(['\r', '\n', '\0'])
    {
        return Err(stale());
    }
    cxmail_db::db::draft_cleanup::ensure_current(desktop, account, &draft.folder, draft.uid)?;
    let epoch = synced_epoch(desktop, account, &draft.folder)?;
    let pointer = if let Some(id) = draft.draft_id.as_deref() {
        Some(cxmail_db::db::drafts::get(desktop, id)?.ok_or_else(stale)?)
    } else {
        cxmail_db::db::drafts::find_by_uid(desktop, account, &draft.folder, draft.uid)?
    };
    if let Some(row) = pointer {
        if row.account_id != account
            || row.folder_name != draft.folder
            || row.current_uid != draft.uid
            || row.uidvalidity == 0
            || epoch.is_some_and(|epoch| epoch != row.uidvalidity)
        {
            return Err(stale());
        }
        if desktop.query_row(
            "SELECT EXISTS(SELECT 1 FROM drafts WHERE draft_id=?1 AND claim_token IS NOT NULL
                AND julianday(claim_expires_at) > julianday('now'))",
            [&row.draft_id],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(stale());
        }
        draft.draft_id = Some(row.draft_id);
        draft.uidvalidity = Some(row.uidvalidity);
    } else {
        // Older drafts may not carry X-CXMail-Draft-ID.
        let exists: bool = desktop.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE account_id=?1 AND folder_name=?2 AND uid=?3)",
            params![account, draft.folder, draft.uid], |r| r.get(0))?;
        if !exists || epoch.is_none() {
            return Err(stale());
        }
        draft.uidvalidity = epoch;
    }
    let duplicate =
        || AppError::General("This draft already has a delivery. Check Outbox and Sent.".into());
    if compose_owns(desktop,account,&draft.folder,draft.uid,draft.uidvalidity)?
        || desktop.query_row(
            "SELECT EXISTS(SELECT 1 FROM send_proposal_items i JOIN scheduled_emails s ON s.id=i.scheduled_email_id
              WHERE s.account_id=?1 AND i.folder=?2 AND i.uid=?3 AND s.status IN ('pending','sending','uncertain')
              AND CASE WHEN json_valid(s.email_json) THEN json_extract(s.email_json,'$.source_draft.uidvalidity') IS NULL ELSE 1 END)",
            params![account,draft.folder,draft.uid], |r| r.get::<_,bool>(0))? {
        return Err(duplicate());
    }
    if let Some(phone) = phone {
        // Existing companion builds only have the exact draft reference and
        // digest. New queues also record the mailbox generation.
        let epochs: bool = phone.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='send_epochs')",
            [],
            |r| r.get(0),
        )?;
        let matched =
            if epochs {
                phone.query_row(
                "SELECT EXISTS(SELECT 1 FROM sends s LEFT JOIN send_epochs e ON e.schedule_id=s.id
                 WHERE s.account=?1 AND s.folder=?2 AND s.uid=?3 AND
                  ((e.uidvalidity=?4 AND s.status IN ('pending','sending','sent','uncertain'))
                    OR (e.uidvalidity IS NULL AND s.status IN ('pending','sending','uncertain'))))",
                params![account,draft.folder,draft.uid,draft.uidvalidity],|r| r.get::<_,bool>(0))?
            } else {
                phone.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sends WHERE account=?1 AND folder=?2 AND uid=?3
                  AND status IN ('pending','sending','uncertain'))",
                    params![account, draft.folder, draft.uid],
                    |r| r.get::<_, bool>(0),
                )?
            };
        if matched {
            return Err(duplicate());
        }
    }
    Ok(())
}

fn synced_epoch(conn: &Connection, account: &str, folder: &str) -> Result<Option<u32>, AppError> {
    Ok(conn.query_row(
        "SELECT uidvalidity FROM sync_state WHERE account_id=?1 AND folder_name=?2 AND uidvalidity>0",
        params![account,folder], |r| r.get(0)).optional()?)
}

fn compose_owns(
    conn: &Connection,
    account: &str,
    folder: &str,
    uid: u32,
    epoch: Option<u32>,
) -> Result<bool, AppError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM scheduled_emails
            WHERE account_id=?1 AND status IN ('held','pending','sending','sent','uncertain')
            AND CASE WHEN json_valid(email_json) THEN
                json_extract(email_json,'$.source_draft.folder')=?2 AND json_extract(email_json,'$.source_draft.uid')=?3
                AND json_extract(email_json,'$.source_draft.uidvalidity')=?4 ELSE 0 END)",
        params![account,folder,uid,epoch], |r| r.get(0))?)
}

/// A proposal's fresh IMAP fetch establishes its digest. If this Mac also
/// knows the mailbox generation, retain it so compose can identify this same
/// revision even after the proposal has moved to Sent.
pub(crate) fn proposal_source(
    desktop: &Connection,
    account: &str,
    item: &ProposalItem,
) -> Result<Option<SourceDraft>, AppError> {
    let pointer = cxmail_db::db::drafts::find_by_uid(desktop, account, &item.folder, item.uid)?;
    let epoch = synced_epoch(desktop, account, &item.folder)?
        .or_else(|| pointer.as_ref().map(|p| p.uidvalidity).filter(|v| *v > 0));
    Ok(epoch.map(|uidvalidity| SourceDraft {
        folder: item.folder.clone(),
        uid: item.uid,
        draft_id: pointer
            .filter(|p| p.uidvalidity == uidvalidity)
            .map(|p| p.draft_id),
        uidvalidity: Some(uidvalidity),
    }))
}

pub(crate) fn already_owned(
    desktop: &Connection,
    phone: Option<&Connection>,
    account: &str,
    item: &ProposalItem,
    source: Option<&SourceDraft>,
) -> Result<bool, AppError> {
    cxmail_db::db::draft_cleanup::ensure_current(desktop, account, &item.folder, item.uid)?;
    if compose_owns(
        desktop,
        account,
        &item.folder,
        item.uid,
        source.and_then(|draft| draft.uidvalidity),
    )? {
        return Ok(true);
    }
    let args = params![account, item.folder, item.uid, item.draft_digest];
    if desktop.query_row(
        "SELECT EXISTS(SELECT 1 FROM send_proposal_items i JOIN scheduled_emails s ON s.id=i.scheduled_email_id
          WHERE s.account_id=?1 AND i.folder=?2 AND i.uid=?3 AND i.draft_digest=?4
            AND s.status IN ('pending','sending','sent','uncertain'))",
        args, |r| r.get::<_,bool>(0))? {
        return Ok(true);
    }
    let Some(phone) = phone else { return Ok(false) };
    Ok(phone.query_row(
        "SELECT EXISTS(SELECT 1 FROM sends WHERE account=?1 AND folder=?2 AND uid=?3 AND digest=?4
             AND status IN ('pending','sending','sent','uncertain'))",
        args,
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_identity_is_revision_and_mailbox_generation_bound() {
        let desktop = Connection::open_in_memory().unwrap();
        cxmail_db::db::schema::initialize(&desktop).unwrap();
        desktop
            .execute(
                "INSERT INTO accounts(id,email,provider,imap_host,smtp_host)
                         VALUES('a','a@example.org','gmail','imap.example.org','smtp.example.org')",
                [],
            )
            .unwrap();
        cxmail_db::db::drafts::link(&desktop, "draft", "a", "Drafts", 42, 7, None).unwrap();
        let mut draft = SourceDraft {
            folder: "Drafts".into(),
            uid: 7,
            draft_id: Some("draft".into()),
            uidvalidity: Some(777),
        };
        validate_source(&desktop, None, "a", &mut draft).unwrap();
        assert_eq!(draft.uidvalidity, Some(42));
        let saved = serde_json::json!({"source_draft":draft}).to_string();
        let id = scheduled::hold(&desktop, "a", &saved, 10).unwrap();
        assert!(validate_source(&desktop, None, "a", &mut draft).is_err());
        scheduled::undo(&desktop, id).unwrap();
        validate_source(&desktop, None, "a", &mut draft).unwrap();
        let phone = Connection::open_in_memory().unwrap();
        phone
            .execute_batch(
                "CREATE TABLE sends(id,account,folder,uid,status);
            INSERT INTO sends VALUES(1,'a','Drafts',7,'pending');
            CREATE TABLE send_epochs(schedule_id,uidvalidity);
            INSERT INTO send_epochs VALUES(1,42);",
            )
            .unwrap();
        assert!(validate_source(&desktop, Some(&phone), "a", &mut draft).is_err());
        phone
            .execute("UPDATE send_epochs SET uidvalidity=1", [])
            .unwrap();
        validate_source(&desktop, Some(&phone), "a", &mut draft).unwrap();
        cxmail_db::db::drafts::link(&desktop, "draft", "a", "Drafts", 42, 8, None).unwrap();
        assert!(validate_source(&desktop, None, "a", &mut draft).is_err());
        draft.uid = 8;
        validate_source(&desktop, None, "a", &mut draft).unwrap();
        desktop.execute("INSERT INTO sync_state(account_id,folder_name,uidvalidity) VALUES('a','Drafts',99)",[]).unwrap();
        assert!(validate_source(&desktop, None, "a", &mut draft).is_err());
    }

    #[test]
    fn review_token_matches_python_and_binds_edits_and_claims() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE scheduled_emails(id INTEGER PRIMARY KEY,account_id,send_at,email_json,status,error_message,created_at,claimed_at);
            INSERT INTO scheduled_emails VALUES(1,'a','when','{}','pending',NULL,'now',NULL)").unwrap();
        let row = scheduled::get_by_id(&c, 1).unwrap().unwrap();
        let key = revision(&row);
        assert_eq!(
            key,
            "76f068ed92d2bec14d3e248c7b8bf2b3e63b0b8926abea1df691c71ca2c1de44"
        );
        scheduled::update_email(&c, &row, "{}", "later").unwrap();
        assert!(cancel_reviewed(&c, 1, &key).is_err());
        let next = scheduled::get_by_id(&c, 1).unwrap().unwrap();
        assert!(scheduled::claim(&c, &next, false).unwrap());
        assert!(cancel_reviewed(&c, 1, &revision(&next)).is_err());
        c.execute("UPDATE scheduled_emails SET status='pending'", [])
            .unwrap();
        cancel_reviewed(&c, 1, &revision(&next)).unwrap();
        assert_eq!(scheduled::get_by_id(&c, 1).unwrap().unwrap().status, "recovered");
    }
}
