//! A second view of the local Remote service's queue. Never create, claim,
//! or replay a companion send here. Only its own worker can deliver one.
use crate::error::AppError;
use rusqlite::{params, Connection, OpenFlags};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Serialize)]
pub struct CompanionQueue {
    active: bool,
    rows: Vec<CompanionSchedule>,
}

#[derive(Serialize)]
pub struct CompanionSchedule {
    id: i64,
    account: String,
    folder: String,
    uid: u32,
    send_at: String,
    status: String,
    recipients: String,
    subject: String,
    revision: String,
}

fn location() -> Result<PathBuf, AppError> {
    dirs::data_dir()
        .map(|root| root.join("com.cxmail.remote").join("scheduled.sqlite"))
        .ok_or_else(|| AppError::General("Cannot locate the companion queue".into()))
}

fn connect(path: &Path, mode: OpenFlags) -> Result<Connection, AppError> {
    let conn = Connection::open_with_flags(path, mode)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    Ok(conn)
}

fn list(path: &Path) -> Result<Option<CompanionQueue>, AppError> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let conn = connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt = conn.prepare("SELECT id,account,folder,uid,send_at,status,recipients,subject,digest
        FROM sends WHERE status IN ('pending','sending','uncertain')
        OR id IN (SELECT id FROM sends WHERE status IN ('cancelled','sent') ORDER BY id DESC LIMIT 25)
        ORDER BY CASE status WHEN 'uncertain' THEN 0 WHEN 'sending' THEN 1 WHEN 'pending' THEN 2 ELSE 3 END,
            CASE WHEN status='pending' THEN due ELSE -created END")?;
    let rows = stmt
        .query_map([], |r| {
            Ok(CompanionSchedule {
                id: r.get(0)?,
                account: r.get(1)?,
                folder: r.get(2)?,
                uid: r.get(3)?,
                send_at: r.get(4)?,
                status: r.get(5)?,
                recipients: r.get(6)?,
                subject: r.get(7)?,
                revision: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let active = path
        .with_extension("sqlite.active")
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|elapsed| elapsed < Duration::from_secs(45));
    Ok(Some(CompanionQueue { active, rows }))
}

#[tauri::command]
pub async fn list_companion_schedules() -> Result<Option<CompanionQueue>, AppError> {
    list(&location()?)
}

#[derive(serde::Deserialize)]
pub struct ReviewedSchedule {
    id: i64,
    account: String,
    folder: String,
    uid: u32,
    send_at: String,
    revision: String,
}

fn cancel(conn: &Connection, row: &ReviewedSchedule) -> Result<(), AppError> {
    if row.id <= 0
        || row.uid == 0
        || row.revision.len() != 64
        || !row.revision.as_bytes().iter().all(u8::is_ascii_hexdigit)
        || row.account.trim().is_empty()
        || row.folder.trim().is_empty()
        || chrono::DateTime::parse_from_rfc3339(&row.send_at).is_err()
    {
        return Err(AppError::General("Invalid companion schedule".into()));
    }
    let changed = conn.execute(
        "UPDATE sends SET status='cancelled',note=NULL
         WHERE status='pending' AND id=?1 AND account=?2 AND folder=?3 AND uid=?4
         AND send_at=?5 AND digest=?6",
        params![
            row.id,
            row.account,
            row.folder,
            row.uid,
            row.send_at,
            row.revision
        ],
    )?;
    if changed != 1 {
        return Err(AppError::NotFound(
            "Schedule changed or was already processed. Refresh Outbox.".into(),
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn cancel_companion_schedule(row: ReviewedSchedule) -> Result<(), AppError> {
    cancel(
        &connect(&location()?, OpenFlags::SQLITE_OPEN_READ_WRITE)?,
        &row,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_local_service_is_not_an_empty_queue_and_cancel_is_snapshot_bound() {
        let temp =
            std::env::temp_dir().join(format!("cxmail-companion-{}.sqlite", uuid::Uuid::new_v4()));
        assert!(list(&temp).unwrap().is_none());
        assert!(!temp.exists());
        let conn = Connection::open(&temp).unwrap();
        conn.execute_batch("CREATE TABLE sends(id,account,folder,uid,send_at,status,recipients,subject,digest,note,due,created)").unwrap();
        let mut row = ReviewedSchedule {
            id: 9,
            account: "a".into(),
            folder: "Drafts".into(),
            uid: 4,
            send_at: "2027-01-01T12:00:00+00:00".into(),
            revision: "b".repeat(64),
        };
        conn.execute("INSERT INTO sends VALUES(9,'a','Drafts',4,?1,'pending','a@b.example','Test',?2,NULL,1,0)",
            params![row.send_at,"a".repeat(64)]).unwrap();
        assert!(!list(&temp).unwrap().unwrap().active);
        assert!(cancel(&conn, &row).is_err());
        row.revision = "a".repeat(64);
        cancel(&conn, &row).unwrap();
        assert!(cancel(&conn, &row).is_err());
        assert_eq!(list(&temp).unwrap().unwrap().rows[0].status, "cancelled");
        conn.execute("UPDATE sends SET status='sending'", [])
            .unwrap();
        assert!(cancel(&conn, &row).is_err());
        drop(conn);
        std::fs::remove_file(temp).unwrap();
    }
}
