//! Shared Agent Mode configuration (`agent-mode.json`), used by both the
//! Desktop Tauri app and the `cxmail-mcp` server so validation and on-disk
//! format stay identical across Desktop, MCP, and CXMail Remote
//! (`remote/agent_mode.py`). Both languages are pinned to the same cases in
//! `specs/fixtures/agent-mode-validation.json`.
//!
//! Every writer goes through [`update_config`]:
//!
//! - **One lock.** `agent-mode.json.lock` is `flock`ed for the whole
//!   read-modify-write. Python takes the same lock, so Desktop, MCP and Remote
//!   never interleave.
//! - **Revision check.** `revision` increases on every write. A caller that
//!   edits a snapshot (Desktop Settings) passes the revision it read; a stale
//!   snapshot is refused instead of restoring a sender the phone removed.
//! - **Activation boundary.** `start_id` is the mailbox's `MAX(messages.id)`
//!   recorded in the SAME atomic write that turns Agent Mode on, and cleared
//!   when it is turned off. Mail that arrived before activation, or while it
//!   was off, can never trigger a run, whichever app flipped the switch.
//!   Callers cannot set it.
//! - **Private, unique temp file.** Created `0600` with `create_new`, then
//!   renamed over the config.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::AppError;

pub const AGENT_MODE_CONFIG_FILE: &str = "agent-mode.json";
pub const AGENT_MODE_LOCK_FILE: &str = "agent-mode.json.lock";

/// T3 runtime modes Agent Mode may launch with. `auto` and `full-access` are
/// deliberately absent: an email-triggered session always pauses for the
/// user's approval before commands (and, by default, before edits).
pub const RUNTIME_MODES: &[&str] = &["approval-required"];
pub const DEFAULT_RUNTIME_MODE: &str = "approval-required";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentModeConfig {
    pub enabled: bool,
    pub allowlist: Vec<String>,
    pub replied_threads: bool,
    pub require_actionable_for_replied: bool,
    pub suppress_initial_push: bool,
    pub accounts: Vec<String>,
    pub max_concurrent: u32,
    pub max_daily_runs: u32,
    pub timeout_seconds: u32,
    pub runtime_mode: String,
    /// Bumped by every write; compare-and-set token for snapshot editors.
    pub revision: u64,
    /// Activation boundary (`MAX(messages.id)` when enabled). Server-managed.
    pub start_id: Option<i64>,
}

impl Default for AgentModeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allowlist: Vec::new(),
            replied_threads: true,
            require_actionable_for_replied: true,
            suppress_initial_push: true,
            accounts: Vec::new(),
            max_concurrent: 2,
            max_daily_runs: 25,
            timeout_seconds: 600,
            runtime_mode: DEFAULT_RUNTIME_MODE.to_string(),
            revision: 0,
            start_id: None,
        }
    }
}

impl AgentModeConfig {
    /// Copy the user-editable settings from `src`, never `revision`/`start_id`.
    pub fn apply_user_fields(&mut self, src: &AgentModeConfig) {
        self.enabled = src.enabled;
        self.allowlist = src.allowlist.clone();
        self.replied_threads = src.replied_threads;
        self.require_actionable_for_replied = src.require_actionable_for_replied;
        self.suppress_initial_push = src.suppress_initial_push;
        self.accounts = src.accounts.clone();
        self.max_concurrent = src.max_concurrent;
        self.max_daily_runs = src.max_daily_runs;
        self.timeout_seconds = src.timeout_seconds;
        self.runtime_mode = src.runtime_mode.clone();
    }
}

fn is_valid_domain(domain: &str) -> bool {
    if domain.is_empty() || domain.len() > 253 || !domain.contains('.') {
        return false;
    }
    domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    })
}

const ENTRY_HINT: &str = "Use an exact email address (name@domain.com) or domain (@domain.com).";

pub fn normalize_allowlist_entry(raw: &str) -> Result<String, AppError> {
    let val = raw.trim().to_ascii_lowercase();
    if val.is_empty()
        || val.len() > 254
        || val.contains('*')
        || val.chars().any(char::is_whitespace)
    {
        return Err(AppError::General(ENTRY_HINT.into()));
    }
    if let Some(domain) = val.strip_prefix('@') {
        if !is_valid_domain(domain) {
            return Err(AppError::General(
                "Invalid domain entry; use @example.com.".into(),
            ));
        }
        return Ok(val);
    }
    let Some((local, domain)) = val.split_once('@') else {
        return Err(AppError::General(ENTRY_HINT.into()));
    };
    if local.is_empty()
        || local.len() > 64
        || local.contains('@')
        || local.contains('<')
        || local.contains('>')
        || !is_valid_domain(domain)
    {
        return Err(AppError::General(ENTRY_HINT.into()));
    }
    Ok(val)
}

pub fn normalize_config(mut cfg: AgentModeConfig) -> Result<AgentModeConfig, AppError> {
    if !(1..=4).contains(&cfg.max_concurrent) {
        return Err(AppError::General(
            "max_concurrent must be between 1 and 4.".into(),
        ));
    }
    if !(1..=100).contains(&cfg.max_daily_runs) {
        return Err(AppError::General(
            "max_daily_runs must be between 1 and 100.".into(),
        ));
    }
    if !(60..=1800).contains(&cfg.timeout_seconds) {
        return Err(AppError::General(
            "timeout_seconds must be between 60 and 1800.".into(),
        ));
    }
    if !RUNTIME_MODES.contains(&cfg.runtime_mode.as_str()) {
        return Err(AppError::General(
            "runtime_mode must be approval-required.".into(),
        ));
    }
    if cfg.revision > (1u64 << 53) {
        return Err(AppError::General("Invalid Agent Mode revision.".into()));
    }
    if cfg.start_id.is_some_and(|s| s < 0) {
        return Err(AppError::General("Invalid Agent Mode start_id.".into()));
    }
    let mut allowlist = BTreeSet::new();
    for entry in &cfg.allowlist {
        allowlist.insert(normalize_allowlist_entry(entry)?);
    }
    cfg.allowlist = allowlist.into_iter().collect();

    let mut seen_accounts = BTreeSet::new();
    let mut accounts = Vec::new();
    for acct in &cfg.accounts {
        let trimmed = acct.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            return Err(AppError::General(
                "Invalid account ID in Agent Mode config.".into(),
            ));
        }
        if seen_accounts.insert(trimmed.to_string()) {
            accounts.push(trimmed.to_string());
        }
    }
    cfg.accounts = accounts;
    Ok(cfg)
}

/// Parse a raw JSON value the way every reader does: unknown keys ignored,
/// wrong types or out-of-range values rejected as a whole.
pub fn parse_config(value: serde_json::Value) -> Result<AgentModeConfig, AppError> {
    let cfg = serde_json::from_value::<AgentModeConfig>(value)
        .map_err(|e| AppError::General(format!("Invalid Agent Mode config: {e}")))?;
    normalize_config(cfg)
}

/// The current config. Missing or invalid files read as the default, which is
/// disabled: a damaged file can never turn Agent Mode on.
pub fn read_config(app_dir: &Path) -> AgentModeConfig {
    match std::fs::read(app_dir.join(AGENT_MODE_CONFIG_FILE)) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| parse_config(v).ok())
            .unwrap_or_default(),
        Err(_) => AgentModeConfig::default(),
    }
}

/// Exclusive `flock` on `agent-mode.json.lock`, released on drop.
struct ConfigLock(std::fs::File);

impl ConfigLock {
    fn acquire(app_dir: &Path) -> Result<Self, AppError> {
        let file = private_options(false)
            .read(true)
            .open(app_dir.join(AGENT_MODE_LOCK_FILE))?;
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: flock on a file descriptor we own for the life of `file`.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if rc != 0 {
                return Err(AppError::Io(std::io::Error::last_os_error()));
            }
        }
        Ok(Self(file))
    }
}

impl Drop for ConfigLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: as above; unlocking a descriptor we still own.
            unsafe {
                libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }
}

fn private_options(create_new: bool) -> std::fs::OpenOptions {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true);
    if create_new {
        opts.create_new(true);
    } else {
        opts.create(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts
}

fn write_private_atomic(app_dir: &Path, cfg: &AgentModeConfig) -> Result<(), AppError> {
    let bytes = serde_json::to_vec_pretty(cfg).map_err(|e| AppError::Parse(e.to_string()))?;
    let pending = app_dir.join(format!(
        ".{AGENT_MODE_CONFIG_FILE}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let result = (|| -> Result<(), AppError> {
        let mut f = private_options(true).open(&pending)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        std::fs::rename(&pending, app_dir.join(AGENT_MODE_CONFIG_FILE))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&pending);
    }
    result
}

/// The one write path. `expected_revision` (when given) must equal the file's
/// current revision. `mailbox_max_id` is only called when this write turns
/// Agent Mode on (or finds it on without a boundary), and a failure there
/// aborts the write, so Agent Mode is never published enabled without one.
pub fn update_config<M, F>(
    app_dir: &Path,
    expected_revision: Option<u64>,
    mailbox_max_id: M,
    mutate: F,
) -> Result<AgentModeConfig, AppError>
where
    M: FnOnce() -> Result<i64, AppError>,
    F: FnOnce(&mut AgentModeConfig) -> Result<(), AppError>,
{
    std::fs::create_dir_all(app_dir)?;
    let _lock = ConfigLock::acquire(app_dir)?;
    let current = read_config(app_dir);
    if let Some(expected) = expected_revision {
        if expected != current.revision {
            return Err(AppError::General(
                "Agent Mode settings changed somewhere else. Reload them and try again.".into(),
            ));
        }
    }
    let mut next = current.clone();
    mutate(&mut next)?;
    next.revision = current.revision + 1;
    next.start_id = if !next.enabled {
        None
    } else if current.enabled && current.start_id.is_some() {
        current.start_id
    } else {
        Some(mailbox_max_id()?.max(0))
    };
    let normalized = normalize_config(next)?;
    write_private_atomic(app_dir, &normalized)?;
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("cxmail-am-core-{tag}-{}", uuid::Uuid::new_v4()))
    }

    fn save(dir: &Path, cfg: AgentModeConfig, max_id: i64) -> Result<AgentModeConfig, AppError> {
        update_config(dir, None, || Ok(max_id), |next| {
            next.apply_user_fields(&cfg);
            Ok(())
        })
    }

    #[test]
    fn allowlist_and_config_validation_round_trips() {
        let dir = temp_dir("rt");
        assert_eq!(read_config(&dir), AgentModeConfig::default());

        let saved = save(
            &dir,
            AgentModeConfig {
                enabled: true,
                allowlist: vec![" Dana@KESTREL.example ".into(), "@KESTREL.example".into(), "dana@kestrel.example".into()],
                max_concurrent: 3,
                ..AgentModeConfig::default()
            },
            41,
        )
        .unwrap();
        assert_eq!(saved.allowlist, vec!["@kestrel.example", "dana@kestrel.example"]);
        assert_eq!(saved.runtime_mode, "approval-required");
        assert_eq!(saved.start_id, Some(41));
        assert_eq!(read_config(&dir), saved);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same cases `remote/test_agent_mode.py` runs, so the two writers can
    /// never disagree about what a valid config is (finding 16).
    #[test]
    fn shared_validation_fixtures_match_python() {
        let fixtures: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../specs/fixtures/agent-mode-validation.json"
        ))
        .unwrap();
        for pair in fixtures["allowlist_valid"].as_array().unwrap() {
            let raw = pair[0].as_str().unwrap();
            assert_eq!(normalize_allowlist_entry(raw).unwrap(), pair[1].as_str().unwrap(), "{raw}");
        }
        for raw in fixtures["allowlist_invalid"].as_array().unwrap() {
            assert!(normalize_allowlist_entry(raw.as_str().unwrap()).is_err(), "{raw}");
        }
        for case in fixtures["config_valid"].as_array().unwrap() {
            let cfg = parse_config(case["input"].clone()).unwrap_or_else(|e| panic!("{case}: {e}"));
            let out = serde_json::to_value(&cfg).unwrap();
            for (k, v) in case["expect"].as_object().unwrap() {
                assert_eq!(&out[k], v, "{case}");
            }
        }
        for case in fixtures["config_invalid"].as_array().unwrap() {
            assert!(parse_config(case.clone()).is_err(), "{case}");
        }
    }

    #[test]
    fn stale_snapshot_is_refused() {
        let dir = temp_dir("rev");
        let first = save(&dir, AgentModeConfig { allowlist: vec!["a@x.example".into()], ..Default::default() }, 1).unwrap();
        // The phone removes the sender.
        update_config(&dir, Some(first.revision), || Ok(1), |n| {
            n.allowlist.clear();
            Ok(())
        })
        .unwrap();
        // Desktop saves the snapshot it read before that: refused.
        let stale = update_config(&dir, Some(first.revision), || Ok(1), |n| {
            n.apply_user_fields(&first);
            Ok(())
        });
        assert!(stale.is_err());
        assert!(read_config(&dir).allowlist.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn activation_boundary_is_recorded_with_enable_and_cleared_on_disable() {
        let dir = temp_dir("act");
        let on = save(&dir, AgentModeConfig { enabled: true, ..Default::default() }, 100).unwrap();
        assert_eq!(on.start_id, Some(100));
        // Staying on keeps the boundary even if the mailbox grew.
        let still = save(&dir, AgentModeConfig { enabled: true, max_concurrent: 3, ..Default::default() }, 105).unwrap();
        assert_eq!(still.start_id, Some(100));
        let off = save(&dir, AgentModeConfig::default(), 107).unwrap();
        assert_eq!(off.start_id, None);
        // Re-enabling after mail 101-110 arrived starts from 110, never 100.
        let again = save(&dir, AgentModeConfig { enabled: true, ..Default::default() }, 110).unwrap();
        assert_eq!(again.start_id, Some(110));
        // A caller cannot smuggle in an older boundary.
        let forged = update_config(&dir, None, || Ok(110), |n| {
            n.start_id = Some(1);
            Ok(())
        })
        .unwrap();
        assert_eq!(forged.start_id, Some(110));
        // A failed boundary read publishes nothing.
        let off = save(&dir, AgentModeConfig::default(), 0).unwrap();
        let failed = update_config(&dir, None, || Err(AppError::General("db".into())), |n| {
            n.enabled = true;
            Ok(())
        });
        assert!(failed.is_err());
        assert_eq!(read_config(&dir), off);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_file_is_private_and_temp_files_are_unique() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("perm");
        save(&dir, AgentModeConfig::default(), 0).unwrap();
        let mode = std::fs::metadata(dir.join(AGENT_MODE_CONFIG_FILE)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // A leftover temp file with the old PID-only name does not block a write.
        std::fs::write(dir.join(format!("{AGENT_MODE_CONFIG_FILE}.tmp.{}", std::process::id())), b"x").unwrap();
        save(&dir, AgentModeConfig::default(), 0).unwrap();
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp") && e.file_name().to_string_lossy().starts_with('.'))
            .count();
        assert_eq!(leftovers, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
