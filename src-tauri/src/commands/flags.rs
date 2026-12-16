//! The outbox for Seen and Flagged changes. One worker serializes IMAP
//! writes. Editors can replace a queued intent while a STORE is in flight.
use crate::db::{self, pending_flags as flags};
use crate::email::imap;
use crate::error::AppError;
use crate::{AppState, LockExt};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::State;

type Db = Arc<Mutex<rusqlite::Connection>>;
static WORKER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn enqueue(
    state: &AppState,
    account: &str,
    folder: &str,
    uids: &[u32],
    flag: flags::Flag,
    desired: bool,
) -> Result<(), AppError> {
    flags::enqueue(
        &mut state.db.safe_lock(),
        account,
        folder,
        uids,
        flag,
        desired,
    )?;
    kick(state.db.clone());
    Ok(())
}

#[tauri::command]
pub fn pending_flag_count(state: State<'_, AppState>) -> Result<u32, AppError> {
    flags::count(&state.db.safe_lock())
}

#[tauri::command]
pub fn retry_pending_flags(state: State<'_, AppState>) {
    kick(state.db.clone());
}

pub(crate) fn kick(db: Db) {
    tauri::async_runtime::spawn(async move {
        // Collapse bursts, including rapid read/unread/read reversals. A
        // periodic tick also handles new edits during a busy or failed pass.
        let Ok(_guard) = WORKER.try_lock() else {
            return;
        };
        tokio::time::sleep(Duration::from_millis(200)).await;
        let Ok(work) = flags::pending(&db.safe_lock()) else {
            return;
        };
        for batch in work
            .chunk_by(|a, b| a.account == b.account && a.folder == b.folder && a.epoch == b.epoch)
        {
            if !matches!(
                tokio::time::timeout(Duration::from_secs(60), deliver(&db, batch)).await,
                Ok(Ok(()))
            ) {
                log::warn!("Mailbox flag sync incomplete. Pending changes will be retried.");
            }
        }
    });
}

async fn deliver(db: &Db, batch: &[flags::Change]) -> Result<(), AppError> {
    let first = &batch[0];
    let Some(account) = db::accounts::get_by_id(&db.safe_lock(), &first.account)? else {
        return Ok(());
    };
    let mut session = imap::connect_for_account(&account).await?;
    let result = async {
        let (epoch, _) = imap::select_folder(&mut session, &first.folder).await?;
        if epoch != first.epoch {
            // The same UID could now be someone else's message.
            flags::invalidate(&db.safe_lock(), first)?;
            return Ok(());
        }
        for change in batch {
            if !flags::current(&db.safe_lock(), change)? {
                continue;
            }
            let name = match change.flag {
                flags::Flag::Seen => "\\Seen",
                flags::Flag::Star => "\\Flagged",
            };
            imap::store_flags(&mut session, change.uid, change.desired, name).await?;
            flags::acknowledge(&db.safe_lock(), change)?;
        }
        Ok(())
    }
    .await;
    let _ = imap::disconnect(session, &account.email).await;
    result
}
