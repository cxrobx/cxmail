//! Runs account sharing (`email::account_share`) in the app: the pairing, the
//! background pass, and the switch in Settings. `docs/account-sharing.md` is the
//! how-to, gotcha #74 the rules.
//!
//! Only the app does this. The helper can hand over a pairing key
//! (`cxmail-helper --share-pair`), but the key does nothing until a person turns
//! sharing on in Settings, and there is no way to do that, or to send an account,
//! from the MCP, the socket bridge, a link or the phone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::watch;

use crate::db::account_share as store;
use crate::email::account_share::live::{Keychain, Live};
use crate::email::account_share::seal::{Folders, Pairing};
use crate::email::account_share::{self as share, Asking, Mac, Retries};
use crate::error::AppError;
use crate::{db, keychain, AppState, LockExt};

/// The pairing in use. Its presence is what "on" means.
const ACTIVE: &str = "account-share:pairing";
/// A key that was delivered but not turned on.
const WAITING: &str = "account-share:waiting-key";
/// What `cxmail-helper --share-pair` reads it from.
pub const KEY_VARIABLE: &str = "CXMAIL_SHARE_KEY";

/// Looking in a folder is cheap, and the courier comes once a minute.
const EVERY: Duration = Duration::from_secs(5);
const SWEEP: Duration = Duration::from_secs(3_600);
/// Before trying again what the Keychain or the database wouldn't do.
const HOLD: i64 = 60;

static STATE: LazyLock<watch::Sender<Option<Arc<Pairing>>>> =
    LazyLock::new(|| watch::channel(None).0);
/// Held for a whole background pass, so that when turning sharing off returns,
/// nothing is still being saved.
static PASS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn folders(app: &AppHandle) -> Result<Folders, AppError> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| AppError::General(format!("No app data folder: {e}")))?;
    Ok(Folders::new(&dir))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The background loop. One per app.
pub async fn run(app: AppHandle) {
    // A developer's build shares the installed app's folder but can't see its
    // pairing key, and must not take that for "off" and clean up.
    if !keychain::is_installed_app() {
        return;
    }
    match load(&app) {
        Ok(Some(pairing)) => {
            STATE.send_replace(Some(Arc::new(pairing)));
        }
        Ok(None) => {}
        Err(e) => log::error!("account sharing stays off until the next launch: {e}"),
    }
    let mut state = STATE.subscribe();
    let mut retries = Retries::default();
    let mut asking = Asking::default();
    let mut looked = false;
    let mut swept: Option<Instant> = None;
    let mut hold = 0;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(EVERY) => {}
            _ = state.changed() => {}
        }
        let refused = share::take_refused();
        let pairing = state.borrow_and_update().clone();
        let (Some(pairing), Some(app_state), Ok(folders)) =
            (pairing, app.try_state::<AppState>(), folders(&app))
        else {
            (asking, looked) = (Asking::default(), false);
            continue;
        };
        let probe = Live::default();
        let mac = Mac {
            db: &app_state.db,
            vault: &Keychain,
            probe: &probe,
            pairing: &pairing,
            folders: &folders,
            now: now(),
            news: AtomicBool::new(false),
        };
        refused.into_iter().for_each(|email| asking.note(email));
        let pass = async {
            let _busy = PASS.lock().await;
            // Off by the time it was our turn: don't bring the folders back.
            if STATE.borrow().is_none() {
                return Vec::new();
            }
            if !folders.ready() {
                if let Err(e) = folders.create() {
                    log::error!("account sharing: no folders: {e}");
                    return Vec::new();
                }
            }
            if swept.is_none_or(|t| t.elapsed() >= SWEEP) {
                if let Err(e) = mac.sweep() {
                    log::warn!("account sharing: could not tidy up: {e}");
                }
                swept = Some(Instant::now());
            }
            let mut changes = Vec::new();
            if mac.now >= hold {
                let mut fine = match mac.send_wanted() {
                    Ok((sent, fine)) => {
                        changes.extend(sent);
                        fine
                    }
                    Err(e) => {
                        log::warn!("account sharing: could not send: {e}");
                        false
                    }
                };
                if !looked {
                    match mac.dead_calendars() {
                        Ok(dead) => {
                            looked = true;
                            dead.into_iter().for_each(|email| asking.note(email));
                        }
                        Err(e) => {
                            log::warn!("account sharing: could not look at calendars: {e}");
                            fine = false;
                        }
                    }
                }
                hold = if fine { 0 } else { mac.now + HOLD };
            }
            for email in asking.due(mac.now) {
                asking.settle(&email, mac.ask(&email).await, mac.now);
            }
            changes.extend(mac.take_in(&mut retries).await);
            changes
        };
        // Turned off mid-pass: stop at the next answer from a server. Saving never
        // pauses, so it can't be cut in half.
        let changes = tokio::select! {
            changes = pass => changes,
            _ = state.changed() => continue,
        };
        if mac.news.load(Ordering::Relaxed) {
            let _ = app.emit("account-share-changed", &changes);
        }
    }
}

fn load(app: &AppHandle) -> Result<Option<Pairing>, AppError> {
    let item = keychain::read_from_keychain_only(ACTIVE)?;
    resume(item, &folders(app)?, || keychain::delete_from_keychain_only(ACTIVE))
}

/// The pairing from last time, if sharing was left on. Turning it off takes the
/// folders away first, so a key without them is one that couldn't be deleted
/// then, never a reason to be on.
fn resume(
    item: Option<String>,
    folders: &Folders,
    forget: impl FnOnce() -> Result<(), AppError>,
) -> Result<Option<Pairing>, AppError> {
    let Some(item) = item else {
        folders.remove()?;
        return Ok(None);
    };
    if !folders.ready() {
        forget()?;
        return Ok(None);
    }
    Pairing::from_item(&item).map(Some)
}

/// `cxmail-helper --share-pair`: keep a delivered key for the person to turn on.
/// Returns the check code. Never replaces a pairing that is in use.
pub fn accept_key(key: &str) -> Result<String, AppError> {
    if !keychain::is_installed_app() {
        return Err(AppError::General("Run the helper inside the installed CXMail.app.".into()));
    }
    if keychain::read_from_keychain_only(ACTIVE)?.is_some() {
        return Err(AppError::General(
            "Account sharing is already on. Turn it off in CXMail's Settings first.".into(),
        ));
    }
    let pairing = Pairing::from_key(key)?;
    keychain::store_in_keychain_only(WAITING, key.trim())?;
    Ok(pairing.check_code())
}

#[derive(Debug, Serialize)]
pub struct ShareAccount {
    pub email: String,
    /// Hidden and outreach accounts, and kinds that can't be shared, can't be sent.
    pub can_send: bool,
}

#[derive(Debug, Serialize)]
pub struct ShareStatus {
    /// `unavailable` (not the installed app), `unpaired`, `ready` or `on`.
    pub state: &'static str,
    /// The same on both Macs when their keys match.
    pub check_code: Option<String>,
    /// When the other Mac was last heard from.
    pub heard_at: Option<i64>,
    pub accounts: Vec<ShareAccount>,
    pub log: Vec<store::LogEntry>,
}

pub fn status(app_state: &AppState) -> Result<ShareStatus, AppError> {
    let (state, check_code) = match STATE.borrow().as_ref() {
        Some(pairing) => ("on", Some(pairing.check_code())),
        None if !keychain::is_installed_app() => ("unavailable", None),
        None => match keychain::read_from_keychain_only(WAITING)? {
            Some(key) => ("ready", Some(Pairing::from_key(&key)?.check_code())),
            None => ("unpaired", None),
        },
    };
    let conn = app_state.db.safe_lock();
    let accounts = db::accounts::list(&conn)?
        .iter()
        .filter(|a| !share::is_private(a))
        .map(|a| ShareAccount { email: a.email.clone(), can_send: share::is_supported(a) })
        .collect();
    Ok(ShareStatus {
        state,
        check_code,
        heard_at: store::last_heard(&conn)?,
        accounts,
        log: store::log_entries(&conn)?,
    })
}

/// `check_code` is the one the person was shown and compared. A key delivered
/// since then is not the one they agreed to.
pub async fn turn_on(app: &AppHandle, check_code: &str) -> Result<(), AppError> {
    let _busy = PASS.lock().await;
    if STATE.borrow().is_some() {
        return Ok(());
    }
    let key = keychain::read_from_keychain_only(WAITING)?
        .ok_or_else(|| AppError::General("This Mac has no pairing key yet.".into()))?;
    let pairing = agreed(&key, check_code)?;
    folders(app)?.create()?;
    // It may be another Mac this time.
    share::start_over(&app.state::<AppState>().db.safe_lock())?;
    keychain::store_in_keychain_only(ACTIVE, &pairing.to_item())?;
    if let Err(e) = keychain::delete_from_keychain_only(WAITING) {
        log::warn!("account sharing: the delivered key is still stored: {e}");
    }
    log::info!("account sharing is on (check code {})", pairing.check_code());
    STATE.send_replace(Some(Arc::new(pairing)));
    Ok(())
}

fn agreed(key: &str, check_code: &str) -> Result<Pairing, AppError> {
    let pairing = Pairing::from_key(key)?;
    if pairing.check_code() != check_code {
        return Err(AppError::General(
            "This Mac was just given another pairing key. Compare the new check code first.".into(),
        ));
    }
    Ok(pairing)
}

/// Stop, forget the key, and throw away anything still sealed with it. Accounts
/// that were already shared stay as they are.
pub async fn turn_off(app: &AppHandle) -> Result<(), AppError> {
    STATE.send_replace(None);
    let _busy = PASS.lock().await;
    // First, because without them the next launch stays off, whatever happens to
    // the keys (`load`).
    let folders = folders(app)?.remove();
    let keys = [ACTIVE, WAITING].map(keychain::delete_from_keychain_only);
    log::info!("account sharing is off");
    folders?;
    keys.into_iter().collect()
}

/// Send one account, picked in Settings, to the other Mac.
pub fn send(app: &AppHandle, email: &str) -> Result<(), AppError> {
    let pairing = STATE
        .borrow()
        .clone()
        .ok_or_else(|| AppError::General("Account sharing is off.".into()))?;
    let app_state = app.state::<AppState>();
    let probe = Live::default();
    Mac {
        db: &app_state.db,
        vault: &Keychain,
        probe: &probe,
        pairing: &pairing,
        folders: &folders(app)?,
        now: now(),
        news: AtomicBool::new(false),
    }
    .send(email)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    fn sources(dir: &Path, into: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, into);
            } else if path.extension().is_some_and(|e| e == "rs" || e == "py" || e == "json") {
                into.push(path);
            }
        }
    }

    /// Rule 8: nothing an agent, a link, the socket or the phone can reach knows
    /// that account sharing exists. A tool for it would have to name it.
    #[test]
    fn rule_8_no_agent_tool_can_reach_account_sharing() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![
            root.join("src/bin/mcp.rs"),
            root.join("crates/cxmail-core/src/bridge.rs"),
            root.join("crates/cxmail-email/src/email/chat_agent.rs"),
            root.join("src/quickask.rs"),
        ];
        for dir in ["crates/cxmail-mcp/src", "src/plugins", "../remote", "../plugin"] {
            let dir = root.join(dir);
            if dir.is_dir() {
                sources(&dir, &mut files);
            }
        }
        assert!(files.len() > 15, "found the files: {}", files.len());
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap().to_lowercase();
            for word in ["account_share", "account-share", "accountshare", "share-pair"] {
                assert!(!text.contains(word), "{} mentions {word}", file.display());
            }
        }
    }

    /// The socket and links are handled in `lib.rs`. It may start the loop and
    /// register the window's commands, and nothing more.
    #[test]
    fn rule_8_the_app_shell_only_starts_it() {
        let lib = include_str!("lib.rs");
        let mentions: Vec<&str> =
            lib.lines().map(str::trim).filter(|l| l.contains("account_share")).collect();
        assert_eq!(
            mentions,
            [
                "pub mod account_share;",
                "commands::account_share::account_share_status,",
                "commands::account_share::account_share_turn_on,",
                "commands::account_share::account_share_turn_off,",
                "commands::account_share::account_share_send,",
                "tauri::async_runtime::spawn(account_share::run(app.handle().clone()));",
            ]
        );
    }

    /// Off stays off after a restart, even when the Keychain wouldn't delete the
    /// key.
    #[test]
    fn a_key_left_behind_does_not_turn_sharing_back_on() {
        use super::{resume, Folders, Pairing};
        let dir = std::env::temp_dir().join(format!("cxmail-resume-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let folders = Folders::new(&dir);
        let item = || Some(Pairing::from_key(&"ab".repeat(32)).unwrap().to_item());

        folders.create().unwrap();
        assert!(resume(item(), &folders, || panic!("in use")).unwrap().is_some());

        // A link where a folder was could lead anywhere, so it doesn't count as one.
        std::fs::remove_dir(folders.inbox()).unwrap();
        std::os::unix::fs::symlink(&dir, folders.inbox()).unwrap();
        assert!(resume(item(), &folders, || Ok(())).unwrap().is_none());
        assert!(folders.create().is_err());

        folders.remove().unwrap();
        assert!(dir.is_dir());
        let mut forgotten = 0;
        for answer in [Err(crate::error::AppError::Keychain("locked".into())), Ok(())] {
            let on = resume(item(), &folders, || {
                forgotten += 1;
                answer
            });
            assert!(!matches!(on, Ok(Some(_))));
        }
        assert_eq!(forgotten, 2, "tried again at every launch");

        // Folders without a key would have the courier deliver to nobody.
        folders.create().unwrap();
        assert!(resume(None, &folders, || Ok(())).unwrap().is_none());
        assert!(!folders.inbox().exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_key_whose_code_was_compared_is_turned_on() {
        let (shown, other) = ("ab".repeat(32), "cd".repeat(32));
        let code = super::Pairing::from_key(&shown).unwrap().check_code();
        assert!(super::agreed(&shown, &code).is_ok());
        assert!(super::agreed(&other, &code).is_err());
        assert!(super::agreed(&shown, "").is_err());
    }

    /// Dev builds and local tools have no Keychain of their own to trust.
    #[test]
    fn a_key_is_only_accepted_by_the_installed_app() {
        let e = super::accept_key(&"ab".repeat(32)).unwrap_err().to_string();
        assert!(e.contains("installed"), "{e}");
        assert!(!e.contains("abab"));
    }
}
