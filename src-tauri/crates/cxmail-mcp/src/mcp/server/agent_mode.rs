//! Agent Mode helpers for `cxmail-mcp`.
//!
//! Shares `agent-mode.json` (beside `cxmail.db`) via `cxmail_core::agent_mode`
//! (one locked, revision-bumping write path; enabling records the activation
//! boundary in the same write) and writes `thread_overrides` into CXMail
//! Remote's `agent-mode.sqlite` using the exact same schema as
//! `remote/agent_mode.py`.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cxmail_core::agent_mode::{
    normalize_allowlist_entry, read_config, update_config as write_shared_config, AgentModeConfig,
};
use cxmail_core::error::AppError;
use rusqlite::{params, Connection, OpenFlags};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct AgentModeRunView {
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
    pub summary: Option<String>,
    pub question: Option<String>,
    pub draft_folder: Option<String>,
    pub draft_uid: Option<u32>,
    pub error: Option<String>,
    pub created: f64,
    pub finished: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ThreadOverrideView {
    pub account_id: String,
    pub thread_key: String,
    pub mode: String,
    pub created: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentModeStatusView {
    pub config: AgentModeConfig,
    pub active_runs: u32,
    pub daily_runs: u32,
    pub thread_overrides: Vec<ThreadOverrideView>,
    pub recent_runs: Vec<AgentModeRunView>,
}

pub fn config_dir_for_db(db_path: &str) -> PathBuf {
    Path::new(db_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn resolve_remote_db(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        return Some(p.to_path_buf());
    }
    if let Some(env) = std::env::var_os("CXMAIL_AGENT_MODE_DB").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(env));
    }
    dirs::data_dir().map(|d| d.join("com.cxmail.remote").join("agent-mode.sqlite"))
}

fn open_remote_rw(path: &Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let conn = Connection::open(path).map_err(|e| format!("open agent-mode.sqlite: {e}"))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| format!("busy_timeout: {e}"))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS thread_overrides (
             account_id TEXT NOT NULL,
             thread_key TEXT NOT NULL,
             mode TEXT NOT NULL CHECK (mode IN ('force', 'mute')),
             start_id INTEGER NOT NULL,
             created REAL NOT NULL,
             PRIMARY KEY (account_id, thread_key)
         );",
    )
    .map_err(|e| format!("init schema: {e}"))?;
    // The correspondent a forced conversation was forced for (Remote adds
    // the same column; whichever writer runs first creates it).
    let has_participant = conn
        .prepare("SELECT 1 FROM pragma_table_info('thread_overrides') WHERE name = 'participant'")
        .and_then(|mut st| st.exists([]))
        .map_err(|e| format!("init schema: {e}"))?;
    if !has_participant {
        conn.execute("ALTER TABLE thread_overrides ADD COLUMN participant TEXT", [])
            .map_err(|e| format!("init schema: {e}"))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(conn)
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn mailbox_max_id(mailbox_conn: &Connection) -> Result<i64, AppError> {
    Ok(mailbox_conn.query_row("SELECT coalesce(max(id), 0) FROM messages", [], |r| r.get(0))?)
}

pub fn set_allowlist(
    app_dir: &Path,
    mailbox_conn: &Connection,
    entry: &str,
    allowed: bool,
) -> Result<(String, AgentModeConfig), String> {
    let norm = normalize_allowlist_entry(entry).map_err(|e| e.to_string())?;
    let saved = write_shared_config(app_dir, None, || mailbox_max_id(mailbox_conn), |cfg| {
        if allowed {
            if !cfg.allowlist.contains(&norm) {
                cfg.allowlist.push(norm.clone());
            }
        } else {
            cfg.allowlist.retain(|e| e != &norm);
        }
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok((norm, saved))
}

#[derive(Debug, Default)]
pub struct ConfigPatch {
    pub enabled: Option<bool>,
    pub replied_threads: Option<bool>,
    pub require_actionable_for_replied: Option<bool>,
    pub suppress_initial_push: Option<bool>,
    pub accounts: Option<Vec<String>>,
    pub max_concurrent: Option<u32>,
    pub max_daily_runs: Option<u32>,
    pub timeout_seconds: Option<u32>,
    pub runtime_mode: Option<String>,
}

pub fn update_config(
    app_dir: &Path,
    mailbox_conn: &Connection,
    patch: ConfigPatch,
) -> Result<AgentModeConfig, String> {
    write_shared_config(app_dir, None, || mailbox_max_id(mailbox_conn), |next| {
        if let Some(v) = patch.enabled {
            next.enabled = v;
        }
        if let Some(v) = patch.replied_threads {
            next.replied_threads = v;
        }
        if let Some(v) = patch.require_actionable_for_replied {
            next.require_actionable_for_replied = v;
        }
        if let Some(v) = patch.suppress_initial_push {
            next.suppress_initial_push = v;
        }
        if let Some(v) = patch.accounts {
            next.accounts = v;
        }
        if let Some(v) = patch.max_concurrent {
            next.max_concurrent = v;
        }
        if let Some(v) = patch.max_daily_runs {
            next.max_daily_runs = v;
        }
        if let Some(v) = patch.timeout_seconds {
            next.timeout_seconds = v;
        }
        if let Some(v) = patch.runtime_mode {
            next.runtime_mode = v;
        }
        Ok(())
    })
    .map_err(|e| e.to_string())
}

pub fn set_thread_override(
    mailbox_conn: &Connection,
    remote_db: &Path,
    account_id: &str,
    folder: &str,
    uid: u32,
    mode: &str,
) -> Result<(), String> {
    if !matches!(mode, "force" | "mute" | "default") {
        return Err("mode must be one of: 'force', 'mute', 'default'.".into());
    }
    if account_id.trim().is_empty() || folder.trim().is_empty() || uid == 0 {
        return Err("account_id, folder, and a positive uid are required.".into());
    }
    let (thread_key, from_email, account_email): (String, Option<String>, Option<String>) = mailbox_conn
        .query_row(
            "SELECT COALESCE(m.thread_root_id, m.message_id, 'uid:' || m.folder_name || ':' || m.uid),
                    m.from_email, a.email
             FROM messages m
             JOIN accounts a ON a.id = m.account_id
             WHERE m.account_id = ?1 AND m.folder_name = ?2 AND m.uid = ?3 AND a.is_active = 1",
            params![account_id, folder, uid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| {
            format!(
                "Message not found or account inactive for account_id={account_id} folder={folder} uid={uid}."
            )
        })?;

    let rconn = open_remote_rw(remote_db)?;
    if mode == "default" {
        rconn
            .execute(
                "DELETE FROM thread_overrides WHERE account_id = ?1 AND thread_key = ?2",
                params![account_id, thread_key],
            )
            .map_err(|e| format!("delete thread override: {e}"))?;
    } else {
        let start_id: i64 = mailbox_conn
            .query_row("SELECT coalesce(max(id), 0) FROM messages", [], |r| r.get(0))
            .map_err(|e| format!("read max message id: {e}"))?;
        // Same rule as Remote's writer: forced for the sender of the message
        // it was forced on, unless that is the user's own address.
        let participant = override_participant(mailbox_conn, account_id, from_email, account_email)?;
        rconn
            .execute(
                "INSERT OR REPLACE INTO thread_overrides(account_id, thread_key, mode, start_id, created, participant)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![account_id, thread_key, mode, start_id, now_secs(), participant],
            )
            .map_err(|e| format!("write thread override: {e}"))?;
    }
    Ok(())
}

/// The correspondent a forced conversation admits: the message's sender,
/// lowercased, unless it is the account address or one of its identities.
fn override_participant(
    mailbox_conn: &Connection,
    account_id: &str,
    from_email: Option<String>,
    account_email: Option<String>,
) -> Result<Option<String>, String> {
    let sender = from_email.unwrap_or_default().trim().to_lowercase();
    if !sender.contains('@') {
        return Ok(None);
    }
    let mut own: Vec<String> = account_email.into_iter().map(|e| e.trim().to_lowercase()).collect();
    let has_identities = mailbox_conn
        .prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'identities'")
        .and_then(|mut st| st.exists([]))
        .map_err(|e| format!("read identities: {e}"))?;
    if has_identities {
        let mut st = mailbox_conn
            .prepare("SELECT email FROM identities WHERE account_id = ?1")
            .map_err(|e| format!("read identities: {e}"))?;
        let rows = st
            .query_map(params![account_id], |r| r.get::<_, Option<String>>(0))
            .map_err(|e| format!("read identities: {e}"))?;
        for e in rows.flatten().flatten() {
            own.push(e.trim().to_lowercase());
        }
    }
    Ok(if own.contains(&sender) { None } else { Some(sender) })
}

pub fn get_status(
    app_dir: &Path,
    remote_db: Option<&Path>,
    limit: usize,
) -> Result<AgentModeStatusView, String> {
    let config = read_config(app_dir);
    let capped = limit.clamp(1, 50) as i64;
    let mut active_runs = 0u32;
    let mut daily_runs = 0u32;
    let mut thread_overrides = Vec::new();
    let mut recent_runs = Vec::new();

    if let Some(path) = remote_db.filter(|p| p.exists()) {
        if let Ok(conn) = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY) {
            let _ = conn.busy_timeout(Duration::from_secs(2));
            let has_runs: bool = conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type='table' AND name='runs'",
                    [],
                    |_| Ok(true),
                )
                .unwrap_or(false);
            if has_runs {
                active_runs = conn
                    .query_row(
                        "SELECT count(*) FROM runs WHERE status IN ('queued','running')",
                        [],
                        |r| r.get::<_, i64>(0),
                    )
                    .unwrap_or(0)
                    .max(0) as u32;
                let cutoff = now_secs() - 86_400.0;
                daily_runs = conn
                    .query_row(
                        "SELECT count(*) FROM runs WHERE created > ?1",
                        params![cutoff],
                        |r| r.get::<_, i64>(0),
                    )
                    .unwrap_or(0)
                    .max(0) as u32;
                if let Ok(mut stmt) = conn.prepare(
                    "SELECT id, account_id, folder_name, uid, from_email, from_name, subject,
                            trigger_reason, status, t3_thread_id, session_url, summary, question,
                            draft_folder, draft_uid, error, created, finished
                     FROM runs ORDER BY created DESC LIMIT ?1",
                ) {
                    if let Ok(rows) = stmt.query_map(params![capped], |r| {
                        Ok(AgentModeRunView {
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
                            summary: r.get(11)?,
                            question: r.get(12)?,
                            draft_folder: r.get(13)?,
                            draft_uid: r
                                .get::<_, Option<i64>>(14)?
                                .and_then(|v| (v > 0).then_some(v as u32)),
                            error: r.get(15)?,
                            created: r.get(16)?,
                            finished: r.get(17)?,
                        })
                    }) {
                        recent_runs = rows.filter_map(Result::ok).collect();
                    }
                }
            }

            let has_overrides: bool = conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type='table' AND name='thread_overrides'",
                    [],
                    |_| Ok(true),
                )
                .unwrap_or(false);
            if has_overrides {
                if let Ok(mut stmt) = conn.prepare(
                    "SELECT account_id, thread_key, mode, created
                     FROM thread_overrides ORDER BY created DESC LIMIT 100",
                ) {
                    if let Ok(rows) = stmt.query_map([], |r| {
                        Ok(ThreadOverrideView {
                            account_id: r.get(0)?,
                            thread_key: r.get(1)?,
                            mode: r.get(2)?,
                            created: r.get(3)?,
                        })
                    }) {
                        thread_overrides = rows.filter_map(Result::ok).collect();
                    }
                }
            }
        }
    }

    Ok(AgentModeStatusView {
        config,
        active_runs,
        daily_runs,
        thread_overrides,
        recent_runs,
    })
}
