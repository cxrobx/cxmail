//! File-based credential store.
//!
//! Stores credentials in an encrypted JSON file in the app data directory.
//! Avoids macOS Keychain access prompts that occur with unsigned dev builds.
//! For production (code-signed) builds, switch to the `macos` module (keyring crate).

use crate::error::AppError;
use crate::LockExt;
use std::collections::HashMap;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static STORE: Mutex<Option<CredentialStore>> = Mutex::new(None);

/// The file as we last read or wrote it.
struct CredentialStore {
    path: PathBuf,
    data: HashMap<String, String>,
    seen: Stamp,
}

/// Which version of the file this is: every save makes a new one.
type Stamp = Option<(u64, i64, i64, u64)>;

fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.ino(), m.mtime(), m.mtime_nsec(), m.size()))
}

fn read_file(path: &Path) -> Result<HashMap<String, String>, AppError> {
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => return Err(AppError::Keychain(format!("Failed to read credentials: {}", e))),
    };
    // XOR obfuscation with a fixed key (not cryptographic security,
    // but prevents casual reading; same protection level as Keychain
    // for an unsigned app that anyone can attach a debugger to)
    serde_json::from_slice(&xor_bytes(&raw, KEY))
        .map_err(|_| {
            AppError::Keychain(
                "CXMail's credentials.dat is damaged. Quit CXMail, move that file out of its \
                 data folder, and try again."
                    .into(),
            )
        })
}

impl CredentialStore {
    /// Replaces the file whole, so another process never reads half of it.
    fn save(&mut self) -> Result<(), AppError> {
        let failed = |e| AppError::Keychain(format!("Failed to write credentials: {}", e));
        let json = serde_json::to_vec(&self.data)
            .map_err(|e| AppError::Keychain(format!("Failed to serialize credentials: {}", e)))?;
        let part = self.path.with_extension(format!("{}.part", uuid::Uuid::new_v4()));
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)
            .and_then(|mut file| {
                file.write_all(&xor_bytes(&json, KEY))?;
                file.sync_all()?;
                std::fs::rename(&part, &self.path)
            });
        if let Err(e) = written {
            let _ = std::fs::remove_file(&part);
            return Err(failed(e));
        }
        self.seen = stamp(&self.path);
        Ok(())
    }
}

const KEY: &[u8] = b"cxmail-credential-store-v1-key!!";

fn xor_bytes(data: &[u8], key: &[u8]) -> Vec<u8> {
    data.iter()
        .enumerate()
        .map(|(i, b)| b ^ key[i % key.len()])
        .collect()
}

fn credential_path() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("com.cxmail.app")
        .join("credentials.dat")
}

/// Bring `slot` up to date with the file. The app, its helper and `cxmail-mcp`
/// all write it, and the MCP runs for days, so a copy read once goes stale: it
/// would keep using a sign-in that was replaced since. A file that can't be read
/// leaves `slot` as it was, still marked old, so the next call looks again.
fn refresh<'a>(
    slot: &'a mut Option<CredentialStore>,
    path: &Path,
) -> Result<&'a mut CredentialStore, AppError> {
    let seen = stamp(path);
    if slot.as_ref().map(|s| s.seen) != Some(seen) {
        let data = read_file(path)?;
        *slot = Some(CredentialStore { path: path.to_path_buf(), data, seen });
    }
    Ok(slot.as_mut().expect("just set"))
}

/// What the file says, or what we last knew when it can't be read.
fn known<'a>(slot: &'a mut Option<CredentialStore>, path: &Path) -> Option<&'a CredentialStore> {
    if let Err(e) = refresh(slot, path) {
        log::warn!("{e}");
    }
    slot.as_ref()
}

/// Change the file, alone. `edit` says whether it changed anything.
fn change(
    slot: &mut Option<CredentialStore>,
    path: &Path,
    edit: impl FnOnce(&mut HashMap<String, String>) -> bool,
) -> Result<(), AppError> {
    let failed = |e| AppError::Keychain(format!("Failed to lock credentials: {}", e));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| AppError::Keychain(format!("Failed to create credential dir: {}", e)))?;
    }
    // Two processes changing it at once would each drop the other's change.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path.with_extension("lock"))
        .map_err(failed)?;
    // SAFETY: the descriptor belongs to `lock`, which outlives the call. Closing
    // it lets go.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(failed(std::io::Error::last_os_error()));
    }
    // Never from memory when the file can't be read: writing that back would drop
    // whatever another process has saved since.
    let store = refresh(slot, path)?;
    if edit(&mut store.data) {
        if let Err(e) = store.save() {
            // Forget what didn't reach the file.
            *slot = None;
            return Err(e);
        }
    }
    Ok(())
}

/// Store a credential.
pub fn store_credential(account_key: &str, value: &str) -> Result<(), AppError> {
    change(&mut STORE.safe_lock(), &credential_path(), |data| {
        data.insert(account_key.to_string(), value.to_string());
        true
    })
}

/// Retrieve a credential. Returns None if not found.
pub fn get_credential(account_key: &str) -> Result<Option<String>, AppError> {
    let mut slot = STORE.safe_lock();
    Ok(known(&mut slot, &credential_path()).and_then(|s| s.data.get(account_key).cloned()))
}

/// Delete a credential. Silently succeeds if not found.
pub fn delete_credential(account_key: &str) -> Result<(), AppError> {
    change(&mut STORE.safe_lock(), &credential_path(), |data| data.remove(account_key).is_some())
}

/// Remove these keys if the file has any of them.
pub fn forget(account_keys: &[String]) -> Result<(), AppError> {
    change(&mut STORE.safe_lock(), &credential_path(), |data| {
        let before = data.len();
        data.retain(|k, _| !account_keys.contains(k));
        data.len() != before
    })
}

/// Return every stored credential as `(key, value)` pairs. Used by the one-time
/// file-store → Keychain migration in the signed app (see `keychain::mod`).
pub fn all_credentials() -> Result<Vec<(String, String)>, AppError> {
    let mut slot = STORE.safe_lock();
    let store = known(&mut slot, &credential_path());
    Ok(store.into_iter().flat_map(|s| &s.data).map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// Read one credential straight from disk, failing on anything but absence.
///
/// [`get_credential`] serves a cache that treats an unreadable or corrupt
/// file as empty, which is fine for mail tokens and wrong for a preference
/// whose absence means "on". Here only a missing file or a missing key is
/// `None`; a read or decode error is an error (round 5 H5).
pub fn get_credential_strict(account_key: &str) -> Result<Option<String>, AppError> {
    read_strict_at(&credential_path(), account_key)
}

/// [`get_credential_strict`] against an explicit file (tests use a temp one).
pub fn read_strict_at(path: &std::path::Path, account_key: &str) -> Result<Option<String>, AppError> {
    Ok(read_file(path)?.get(account_key).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_read_fails_on_a_corrupt_file_and_only_absence_is_none() {
        let dir = std::env::temp_dir().join(format!("cxmail-fs-strict-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("credentials.dat");
        assert_eq!(read_strict_at(&path, "k").unwrap(), None, "missing file is absence");
        std::fs::write(&path, b"\x00garbage not json").unwrap();
        assert!(read_strict_at(&path, "k").is_err(), "a corrupt file is an error, not empty");
        let json = serde_json::to_vec(&HashMap::from([("k".to_string(), "off".to_string())])).unwrap();
        std::fs::write(&path, xor_bytes(&json, KEY)).unwrap();
        assert_eq!(read_strict_at(&path, "k").unwrap(), Some("off".into()));
        assert_eq!(read_strict_at(&path, "other").unwrap(), None, "missing key is absence");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The MCP server runs for days beside the app. What one of them saves, the
    /// other has to see, and neither may undo the other's change.
    #[test]
    fn two_processes_share_one_file() {
        let dir = std::env::temp_dir().join(format!("cxmail-fs-two-{}", uuid::Uuid::new_v4()));
        let path = dir.join("credentials.dat");
        // Each slot is one process's memory of the file.
        let (mut app, mut mcp) = (None, None);
        let put = |slot: &mut _, key: &str, value: &str| {
            change(slot, &path, |data| {
                data.insert(key.into(), value.into());
                true
            })
            .unwrap()
        };
        let get = |slot: &mut _, key: &str| known(slot, &path).and_then(|s| s.data.get(key).cloned());

        put(&mut app, "dana:refresh", "dead");
        assert_eq!(get(&mut mcp, "dana:refresh").as_deref(), Some("dead"));
        change(&mut app, &path, |data| data.remove("dana:refresh").is_some()).unwrap();
        assert_eq!(get(&mut mcp, "dana:refresh"), None, "a running process notices");
        put(&mut mcp, "lee:access", "new");
        put(&mut app, "sam:access", "new");
        assert_eq!(get(&mut app, "dana:refresh"), None, "and doesn't bring it back");
        for slot in [&mut app, &mut mcp] {
            assert_eq!(get(slot, "lee:access").as_deref(), Some("new"));
            assert_eq!(get(slot, "sam:access").as_deref(), Some("new"));
        }

        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left.len(), 2, "the file and its lock, no leftovers: {left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saving one thing while the file can't be read would write back an old copy
    /// of everything else, or nothing at all.
    #[test]
    fn a_file_that_cannot_be_read_is_never_written_over() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cxmail-fs-shut-{}", uuid::Uuid::new_v4()));
        let path = dir.join("credentials.dat");
        let put = |slot: &mut _, key: &str| {
            change(slot, &path, |data| data.insert(key.into(), "x".into()).is_none())
        };
        let get = |slot: &mut _, key: &str| known(slot, &path).and_then(|s| s.data.get(key).cloned());
        let mut mcp = None;
        put(&mut mcp, "dana").unwrap();
        // Another process saves more, and the file can't be read just then.
        put(&mut None, "lee").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        for slot in [&mut mcp, &mut None] {
            assert!(put(slot, "sam").is_err());
        }
        assert!(get(&mut mcp, "dana").is_some(), "what it knew still works");
        assert_eq!(get(&mut None, "dana"), None);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(get(&mut mcp, "lee").is_some(), "and it looks again");
        put(&mut mcp, "sam").unwrap();
        assert_eq!(read_file(&path).unwrap().len(), 3);
        // Damaged is the same: refused, and left for a person to look at.
        std::fs::write(&path, b"garbage").unwrap();
        for slot in [&mut mcp, &mut None] {
            assert!(put(slot, "kim").is_err());
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"garbage");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn writers_at_the_same_moment_all_keep_their_change() {
        let dir = std::env::temp_dir().join(format!("cxmail-fs-many-{}", uuid::Uuid::new_v4()));
        let path = dir.join("credentials.dat");
        std::thread::scope(|scope| {
            for writer in 0..6 {
                let path = &path;
                scope.spawn(move || {
                    let mut slot = None;
                    for n in 0..5 {
                        change(&mut slot, path, |data| {
                            data.insert(format!("{writer}-{n}"), "x".into());
                            true
                        })
                        .unwrap();
                    }
                });
            }
        });
        assert_eq!(read_file(&path).unwrap().len(), 30);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
