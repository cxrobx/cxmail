//! Only attempt draft cleanup after a recorded SMTP acceptance. No SMTP
//! retry is ever tied to this best-effort operation.
use crate::{
    db,
    email::{draft_revisions, imap},
    error::AppError,
    LockExt,
};
use std::sync::{Arc, Mutex};

type Db = Arc<Mutex<rusqlite::Connection>>;

#[derive(serde::Deserialize)]
struct Revision {
    folder: String,
    uid: u32,
    uidvalidity: u32,
    draft_id: String,
}

impl Revision {
    fn matches(&self, scan: &draft_revisions::DraftScan) -> bool {
        self.uidvalidity > 0
            && self.uidvalidity == scan.uidvalidity
            && scan.revisions(&self.draft_id).last() == Some(&self.uid)
    }
}

pub(crate) fn after_send(db: &Db, id: i64) {
    let db = db.clone();
    tokio::spawn(async move {
        let outcome =
            tokio::time::timeout(std::time::Duration::from_secs(60), cleanup(&db, id)).await;
        if !matches!(outcome, Ok(Ok(()))) {
            log::warn!("Sent Outbox item {id}. Its draft may need manual cleanup.");
        }
    });
}

async fn cleanup(db: &Db, id: i64) -> Result<(), AppError> {
    let (account, source, trash) = {
        let conn = db.safe_lock();
        let Some(row) = db::scheduled::get_by_id(&conn, id)?.filter(|r| r.status == "sent") else {
            return Ok(());
        };
        #[derive(serde::Deserialize)]
        struct Metadata {
            source_draft: Option<Revision>,
        }
        // A legacy draft with no stable ID must never be identified by UID alone.
        let Ok(Metadata {
            source_draft: Some(source),
        }) = serde_json::from_str(&row.email_json)
        else {
            return Ok(());
        };
        let Some(account) = db::accounts::get_by_id(&conn, &row.account_id)? else {
            return Ok(());
        };
        let folder =
            |kind| db::folders::folder_for_account(&conn, &account.id, &account.provider, kind);
        let trash = folder("trash");
        if source.folder != folder("drafts") || source.folder == trash {
            return Ok(());
        }
        (account, source, trash)
    };

    let mut session = imap::connect_for_account(&account).await?;
    let scan = draft_revisions::scan(&mut session, &source.folder).await?;
    if !source.matches(&scan) {
        return Ok(());
    }
    let token = uuid::Uuid::new_v4().to_string();
    {
        let conn = db.safe_lock();
        let tx = conn.unchecked_transaction()?;
        let Some(pointer) = db::drafts::get(&tx, &source.draft_id)? else {
            return Ok(());
        };
        if pointer.account_id != account.id
            || pointer.folder_name != source.folder
            || pointer.uidvalidity != source.uidvalidity
            || db::drafts::claim(&tx, &source.draft_id, source.uid, &token)?
                != db::drafts::ClaimOutcome::Claimed
        {
            return Ok(());
        }
        tx.commit()?;
    }
    // The scan left exactly this mailbox selected. The edit claim is
    // short-lived even if the connection dies or the app quits.
    let result = imap::move_message(&mut session, source.uid, &trash).await;
    {
        let conn = db.safe_lock();
        db::drafts::release(&conn, &source.draft_id, &token)?;
        if result.is_ok() {
            conn.execute("DELETE FROM messages WHERE account_id=?1 AND folder_name=?2 AND uid=?3
              AND EXISTS(SELECT 1 FROM sync_state WHERE account_id=?1 AND folder_name=?2 AND uidvalidity=?4)",
              rusqlite::params![account.id,source.folder,source.uid,source.uidvalidity])?;
        }
    }
    let _ = imap::disconnect(session, &account.email).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retains_replaced_or_reused_uids() {
        let source = Revision {
            folder: "Drafts".into(),
            uid: 7,
            uidvalidity: 42,
            draft_id: "original".into(),
        };
        let mut scan = draft_revisions::DraftScan {
            uidnext: 8,
            uidvalidity: 42,
            drafts: Default::default(),
        };
        scan.drafts.insert("other".into(), vec![7]);
        assert!(!source.matches(&scan));
        scan.drafts.clear();
        scan.drafts.insert("original".into(), vec![7]);
        assert!(source.matches(&scan));
        scan.uidvalidity = 43;
        assert!(!source.matches(&scan));
        scan.uidvalidity = 42;
        scan.drafts.insert("original".into(), vec![7, 8]);
        assert!(!source.matches(&scan));
    }
}
