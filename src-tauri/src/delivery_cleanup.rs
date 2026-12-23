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
            source_draft: Option<draft_revisions::Revision>,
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
    let result = draft_revisions::trash_sent(&mut session, db, &account.id, &source, &trash).await;
    let _ = imap::disconnect(session, &account.email).await;
    result
}
