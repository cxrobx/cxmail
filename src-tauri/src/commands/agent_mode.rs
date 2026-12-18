//! Agent Mode settings (shared with CXMail Remote via `agent-mode.json`) and
//! read-only activity view over the companion's `agent-mode.sqlite`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use cxmail_core::agent_mode::{read_config, update_config};
pub use cxmail_core::agent_mode::AgentModeConfig;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::error::AppError;
use crate::{AppState, LockExt};

#[derive(Debug, Clone, Serialize)]
pub struct AgentModeRun {
    pub id: String,
    pub account_id: String,
    pub folder_name: String,
    pub uid: u32,
    pub from_email: Option<String>,
    pub from_name: Option<String>,
    pub subject: Option<String>,
    pub trigger_reason: String,
    pub status: String,
    pub t3_thread_id: Option<String>,
    pub session_url: Option<String>,
    pub project: Option<String>,
    pub summary: Option<String>,
    pub question: Option<String>,
    pub draft_folder: Option<String>,
    pub draft_uid: Option<u32>,
    pub error: Option<String>,
    pub created: f64,
    pub finished: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentModeActivity {
    pub active: bool,
    pub daily_runs: u32,
    pub runs: Vec<AgentModeRun>,
}

fn companion_db_path() -> Result<PathBuf, AppError> {
    dirs::data_dir()
        .map(|root| root.join("com.cxmail.remote").join("agent-mode.sqlite"))
        .ok_or_else(|| AppError::General("Cannot locate Agent Mode activity database".into()))
}

fn list_activity_from_path(path: &Path) -> Result<Option<AgentModeActivity>, AppError> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    let mut stmt = conn.prepare(
        "SELECT id, account_id, folder_name, uid, from_email, from_name, subject,
                trigger_reason, status, t3_thread_id, session_url, project,
                summary, question, draft_folder, draft_uid, error, created, finished
         FROM runs
         ORDER BY created DESC
         LIMIT 50",
    )?;
    let runs = stmt
        .query_map([], |r| {
            Ok(AgentModeRun {
                id: r.get(0)?,
                account_id: r.get(1)?,
                folder_name: r.get(2)?,
                uid: r.get::<_, i64>(3)?.max(0) as u32,
                from_email: r.get(4)?,
                from_name: r.get(5)?,
                subject: r.get(6)?,
                trigger_reason: r.get(7)?,
                status: r.get(8)?,
                t3_thread_id: r.get(9)?,
                session_url: r.get(10)?,
                project: r.get(11)?,
                summary: r.get(12)?,
                question: r.get(13)?,
                draft_folder: r.get(14)?,
                draft_uid: r.get::<_, Option<i64>>(15)?.and_then(|v| (v > 0).then_some(v as u32)),
                error: r.get(16)?,
                created: r.get(17)?,
                finished: r.get(18)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let cutoff = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        - 86_400.0;
    let daily_runs: u32 = conn
        .query_row("SELECT count(*) FROM runs WHERE created > ?1", [cutoff], |r| r.get::<_, i64>(0))
        .unwrap_or(0)
        .max(0) as u32;

    let heartbeat = PathBuf::from(format!("{}.active", path.display()));
    let active = heartbeat
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|elapsed| elapsed < Duration::from_secs(60));

    Ok(Some(AgentModeActivity {
        active,
        daily_runs,
        runs,
    }))
}

fn link_safe(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '_' | '-'))
}

fn desktop_t3_url(session_url: &str) -> Result<String, AppError> {
    let rest = session_url
        .strip_prefix("https://app.t3.codes/threads/")
        .or_else(|| session_url.strip_prefix("t3code://threads/"))
        .ok_or_else(|| AppError::General("Unsupported Agent Mode session link.".into()))?;
    let (env, thread) = rest
        .split_once('/')
        .ok_or_else(|| AppError::General("Malformed T3 thread link.".into()))?;
    if !link_safe(env) || !link_safe(thread) {
        return Err(AppError::General("Unsafe characters in T3 thread link.".into()));
    }
    Ok(format!("t3code://threads/{env}/{thread}"))
}

#[tauri::command]
pub async fn get_agent_mode_config(app: AppHandle) -> Result<AgentModeConfig, AppError> {
    let app_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| AppError::General(e.to_string()))?;
    Ok(read_config(&app_dir))
}

/// Save the settings the Desktop UI shows. `config.revision` must be the
/// revision the UI loaded: a stale snapshot is refused rather than undoing a
/// change made from the phone or an agent. Turning Agent Mode on records the
/// activation boundary from this app's own database in the same write (it
/// never touches Remote's runtime database, which Desktop opens read-only).
#[tauri::command]
pub async fn set_agent_mode_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: AgentModeConfig,
) -> Result<AgentModeConfig, AppError> {
    let app_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| AppError::General(e.to_string()))?;
    save_from_snapshot(&app_dir, &config, || {
        let conn = state.db.safe_lock();
        mailbox_max_id(&conn)
    })
}

fn mailbox_max_id(conn: &Connection) -> Result<i64, AppError> {
    Ok(conn.query_row("SELECT coalesce(max(id), 0) FROM messages", [], |r| r.get(0))?)
}

fn save_from_snapshot(
    app_dir: &Path,
    snapshot: &AgentModeConfig,
    max_id: impl FnOnce() -> Result<i64, AppError>,
) -> Result<AgentModeConfig, AppError> {
    update_config(app_dir, Some(snapshot.revision), max_id, |next| {
        next.apply_user_fields(snapshot);
        Ok(())
    })
}

#[tauri::command]
pub async fn list_agent_mode_runs() -> Result<Option<AgentModeActivity>, AppError> {
    list_activity_from_path(&companion_db_path()?)
}

#[tauri::command]
pub async fn open_agent_session_url(session_url: String) -> Result<(), AppError> {
    let url = desktop_t3_url(&session_url)?;
    let status = Command::new("/usr/bin/open")
        .arg(&url)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| AppError::General(format!("Couldn't open T3 Code: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(AppError::General("T3 Code did not open the session link.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cxmail_core::agent_mode::normalize_config;

    #[test]
    fn desktop_save_checks_revision_and_records_boundary() {
        let dir = std::env::temp_dir().join(format!("cxmail-am-{}", uuid::Uuid::new_v4()));
        let loaded = read_config(&dir);
        let saved = save_from_snapshot(
            &dir,
            &AgentModeConfig { enabled: true, allowlist: vec!["Dana@KESTREL.example".into()], ..loaded.clone() },
            || Ok(55),
        )
        .unwrap();
        assert_eq!(saved.allowlist, vec!["dana@kestrel.example"]);
        assert_eq!(saved.start_id, Some(55));
        assert_eq!(saved.revision, loaded.revision + 1);
        // The same (now stale) snapshot again is refused.
        assert!(save_from_snapshot(&dir, &AgentModeConfig { enabled: true, ..loaded }, || Ok(60)).is_err());
        assert!(normalize_config(AgentModeConfig { runtime_mode: "full-access".into(), ..AgentModeConfig::default() }).is_err());
        // The per-run T3 credential has an approval-required ceiling, so a
        // broader mode could never launch: it is refused outright.
        assert!(normalize_config(AgentModeConfig { runtime_mode: "auto-accept-edits".into(), ..AgentModeConfig::default() }).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_t3_url_only_accepts_safe_thread_links() {
        assert_eq!(
            desktop_t3_url("https://app.t3.codes/threads/env-1/mcp:t-9").unwrap(),
            "t3code://threads/env-1/mcp:t-9"
        );
        assert!(desktop_t3_url("https://evil.example/threads/a/b").is_err());
        assert!(desktop_t3_url("https://app.t3.codes/threads/env-1/../evil").is_err());
    }

    #[test]
    fn reads_companion_activity_read_only() {
        let path = std::env::temp_dir().join(format!("cxmail-am-runs-{}.sqlite", uuid::Uuid::new_v4()));
        assert!(list_activity_from_path(&path).unwrap().is_none());
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE runs (
                id TEXT PRIMARY KEY, message_key TEXT UNIQUE NOT NULL,
                account_id TEXT NOT NULL, folder_name TEXT NOT NULL, uid INTEGER NOT NULL,
                thread_key TEXT NOT NULL, from_email TEXT, from_name TEXT, subject TEXT,
                trigger_reason TEXT NOT NULL, status TEXT NOT NULL, t3_thread_id TEXT,
                session_url TEXT, project TEXT, summary TEXT, question TEXT,
                draft_folder TEXT, draft_uid INTEGER, error TEXT,
                fallback_notify INTEGER NOT NULL DEFAULT 0, created REAL NOT NULL,
                started REAL, finished REAL, notified REAL
            );
            INSERT INTO runs(id,message_key,account_id,folder_name,uid,thread_key,from_email,from_name,subject,trigger_reason,status,summary,draft_folder,draft_uid,created)
            VALUES('am_1','k1','a','INBOX',5,'t1','dana@kestrel.example','Dana','Staging','allowlist','ready','Fixed config','Drafts',12,1900000000.0);",
        )
        .unwrap();
        drop(conn);

        let activity = list_activity_from_path(&path).unwrap().unwrap();
        assert_eq!(activity.runs.len(), 1);
        assert_eq!(activity.runs[0].status, "ready");
        assert_eq!(activity.runs[0].draft_uid, Some(12));
        let _ = std::fs::remove_file(&path);
    }
}
