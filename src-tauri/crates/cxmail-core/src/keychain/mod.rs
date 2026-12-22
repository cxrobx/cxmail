pub mod macos;
pub mod macos_acl;
pub mod file_store;

use crate::error::AppError;
use std::collections::HashSet;

// Credential-store backend is chosen by RUNTIME CAPABILITY, not by
// `debug_assertions`. The macOS Keychain is only reliable for the distributed,
// code-signed `.app` bundle (and its bundled, signed helper). Unsigned local
// binaries — `cxmail-mcp`, `cxmail-helper` dev builds, `cargo`/`tauri dev` —
// cannot access the Keychain without access-denied errors or auth prompts
// (gotcha #6), so the file store is their primary. One code path serves both:
// the signed app WRITES to the Keychain (file-store fallback covers the one-time
// migration window); everything else writes the file store.
//
// READS are ordered per-process to avoid prompts on the hot path but still reach
// everything: the app tries Keychain then file store, local tools try file store
// then Keychain. That last fallback is not optional — without it an unbundled
// binary cannot see any credential the installed app created, which is precisely
// how `cxmail-mcp` ended up reporting "Calendar is not connected" for a calendar
// the app had already synced. See `get_credential`.

/// True when this process is the distributed, code-signed `.app` bundle (or its
/// bundled helper) — i.e. running from inside `…/cxmail.app/Contents/…`. That is
/// the only context where the macOS Keychain is dependable, so it decides which
/// store is *primary*: true → Keychain, false → file store. It no longer means
/// "never touch the Keychain" — reads fall back across the boundary in both
/// directions so neither process is blind to the other's credentials.
fn use_keychain() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(is_bundle_path))
        .unwrap_or(false)
}

/// Pure predicate: does this executable path live inside a macOS `.app` bundle?
/// Extracted from [`use_keychain`] so the store-selection rule is unit-testable
/// without depending on where the test binary happens to run from.
fn is_bundle_path(exe_path: &str) -> bool {
    exe_path.contains(".app/Contents/")
}

/// Retrieve a credential, trying both stores in whichever order avoids a prompt.
///
/// The signed app prefers the Keychain and falls back to the file store on miss
/// or error (the one-time migration window, plus any transient Keychain failure).
///
/// Local tools read the **file store first** and only consult the Keychain for
/// keys it does not have. That ordering is load-bearing in both directions:
///
/// * Reading the file store first means the credentials `cxmail-mcp` already
///   uses every day (mail tokens, present in both stores since the migration)
///   never touch the Keychain, so the common path stays prompt-free.
/// * Falling through to the Keychain at all is what makes a credential written
///   *only* by the installed app reachable from an unbundled binary. Calendar
///   grants are the case that exposed this: the app stored them in the Keychain,
///   the MCP read only the file store, and every calendar tool reported
///   "Calendar is not connected" while the app synced perfectly.
///
/// An unsigned binary may get a Keychain ACL prompt on that fallback. That is
/// acceptable for keys it would otherwise be unable to read at all, and a denial
/// degrades to `None` rather than an error (gotcha #6).
pub fn get_credential(account_key: &str) -> Result<Option<String>, AppError> {
    if use_keychain() {
        match macos::get_credential(account_key) {
            Ok(Some(value)) => return Ok(Some(value)),
            Ok(None) => {} // not in Keychain yet — fall through to the file store
            Err(e) => log::warn!("keychain get failed for {account_key}, using file store: {e}"),
        }
        return file_store::get_credential(account_key);
    }

    if let Some(value) = file_store::get_credential(account_key)? {
        return Ok(Some(value));
    }
    match macos::get_credential(account_key) {
        Ok(value) => Ok(value),
        Err(e) => {
            log::warn!("keychain fallback failed for {account_key}: {e}");
            Ok(None)
        }
    }
}

/// Like [`get_credential`], but a storage error is an error, never `None`.
///
/// `get_credential` turns a Keychain failure into a file-store read (signed
/// app) or `None` (local tools), which is right for mail tokens and wrong
/// for a preference whose absence means "on": a denied or broken Keychain
/// read would then silently become the permissive default. Callers that must
/// fail closed (Agent Mode's admission gate) use this instead. Same store
/// order; a miss falls through, an error stops. The file store is read
/// straight from disk, so a corrupt or unreadable file is an error too,
/// never an empty store.
pub fn get_credential_strict(account_key: &str) -> Result<Option<String>, AppError> {
    read_strict(
        use_keychain(),
        || macos::get_credential(account_key),
        || file_store::get_credential_strict(account_key),
    )
}

/// The store order of [`get_credential`], with every error preserved.
pub fn read_strict(
    keychain_first: bool,
    keychain: impl FnOnce() -> Result<Option<String>, AppError>,
    file: impl FnOnce() -> Result<Option<String>, AppError>,
) -> Result<Option<String>, AppError> {
    if keychain_first {
        if let Some(value) = keychain()? {
            return Ok(Some(value));
        }
        return file();
    }
    if let Some(value) = file()? {
        return Ok(Some(value));
    }
    keychain()
}

/// Store a credential. In the signed app, writes to the Keychain, falling back to
/// the file store only if the Keychain write fails. Local tools write the file
/// store directly.
pub fn store_credential(account_key: &str, value: &str) -> Result<(), AppError> {
    if use_keychain() {
        match macos::store_credential(account_key, value) {
            Ok(()) => return Ok(()),
            Err(e) => log::warn!("keychain store failed for {account_key}, using file store: {e}"),
        }
    }
    file_store::store_credential(account_key, value)
}

/// Store what a person just signed in with, and make sure it is what everything
/// reads from now on: an older password left in either store would go to whatever
/// server the account was just changed to.
pub fn store_and_check(account_key: &str, value: &str) -> Result<(), AppError> {
    if use_keychain() {
        keep(
            value,
            || macos::store_credential(account_key, value),
            || macos::get_credential(account_key),
            || file_store::forget(&[account_key.to_string()]),
            || file_store::store_credential(account_key, value),
        )?;
    } else {
        file_store::store_credential(account_key, value)?;
    }
    check_kept(value, get_credential_strict(account_key))
}

/// The installed app's half of [`store_and_check`].
fn keep(
    value: &str,
    store: impl FnOnce() -> Result<(), AppError>,
    stored: impl FnOnce() -> Result<Option<String>, AppError>,
    forget_file: impl FnOnce() -> Result<(), AppError>,
    store_in_file: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    // Local tools read the file first, so an older copy that can't be removed is as
    // bad as not being saved.
    let Err(refused) = store() else { return forget_file() };
    match stored()? {
        // Being put back, and never gone. Or the same one was typed again.
        Some(old) if old == value => forget_file(),
        // The app would go on reading the old one. The file is no place for either.
        Some(_) => {
            log::warn!("the Keychain kept the old sign-in: {refused}");
            Err(AppError::Keychain("The Keychain kept the old sign-in. Try again.".into()))
        }
        None => store_in_file(),
    }
}

fn check_kept(value: &str, read: Result<Option<String>, AppError>) -> Result<(), AppError> {
    if read?.as_deref() != Some(value) {
        return Err(AppError::Keychain("The Keychain kept the old sign-in. Try again.".into()));
    }
    Ok(())
}

static SIGN_IN_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Hold this while saving a sign-in's several items. Account sharing checks that
/// the one it is replacing is still the dead one, and a person signing in at that
/// moment must not slip between the check and the save. Never hold it across an
/// await.
pub fn sign_in_turn() -> std::sync::MutexGuard<'static, ()> {
    crate::LockExt::safe_lock(&SIGN_IN_TURN)
}

/// Is this the installed, signed app (or its bundled helper)?
pub fn is_installed_app() -> bool {
    use_keychain()
}

/// Store in the Keychain or fail. [`store_credential`] falls back to the file
/// store, which is scrambled with a fixed key rather than encrypted. Good enough
/// for a developer's own tokens, not for a sign-in that arrived from another Mac
/// or the key that opens one (gotcha #74).
pub fn store_in_keychain_only(account_key: &str, value: &str) -> Result<(), AppError> {
    if !use_keychain() {
        return Err(AppError::Keychain("only the installed app can store this".into()));
    }
    macos::store_credential(account_key, value)
}

/// The reading half of [`store_in_keychain_only`]. Not being able to look is an
/// error, never "there is none".
pub fn read_from_keychain_only(account_key: &str) -> Result<Option<String>, AppError> {
    if !use_keychain() {
        return Err(AppError::Keychain("only the installed app can read this".into()));
    }
    macos::get_credential(account_key)
}

pub fn delete_from_keychain_only(account_key: &str) -> Result<(), AppError> {
    if !use_keychain() {
        return Ok(());
    }
    macos::delete_credential(account_key)
}

/// Drop the file store's copies of credentials that were just replaced in the
/// Keychain. Local tools (`cxmail-mcp`) read the file store first, so an old
/// copy would keep them on the dead sign-in.
pub fn forget_file_copies(account_keys: &[String]) -> Result<(), AppError> {
    file_store::forget(account_keys)
}

/// Delete a credential from **both** stores, so a token can't linger in one and
/// be resurrected by the other's fallback path in [`get_credential`].
///
/// Best-effort on the Keychain side for unbundled binaries: they may lack the
/// ACL to delete a key the signed app created, and failing the whole call for
/// that would leave the file store untouched too. A stale Keychain entry is
/// logged rather than fatal.
pub fn delete_credential(account_key: &str) -> Result<(), AppError> {
    let file_res = file_store::delete_credential(account_key);
    if use_keychain() {
        return macos::delete_credential(account_key);
    }
    if let Err(e) = macos::delete_credential(account_key) {
        log::warn!("keychain delete skipped for {account_key}: {e}");
    }
    file_res
}

/// One-time migration: copy any credentials present in the file store but missing
/// from the Keychain into the Keychain. Runs only in the signed app (a no-op
/// elsewhere) and is idempotent, so it is safe to call on every launch. The file
/// store is intentionally left intact so local unsigned tools (e.g. `cxmail-mcp`)
/// keep reading it. Returns the number of credentials copied.
pub fn migrate_file_store_to_keychain() -> Result<usize, AppError> {
    if !use_keychain() {
        return Ok(0);
    }
    let file_creds = file_store::all_credentials()?;
    let keychain_has: HashSet<String> = file_creds
        .iter()
        .filter(|(k, _)| matches!(macos::get_credential(k), Ok(Some(_))))
        .map(|(k, _)| k.clone())
        .collect();

    let mut migrated = 0usize;
    for (key, value) in plan_migration(&file_creds, &keychain_has) {
        match macos::store_credential(&key, &value) {
            Ok(()) => migrated += 1,
            Err(e) => log::warn!("keychain migration failed for {key}: {e}"),
        }
    }
    if migrated > 0 {
        log::info!("migrated {migrated} credential(s) from file store to keychain");
    }
    Ok(migrated)
}

/// Marker recording that the one-time ACL repair has run. Deleting this file
/// forces the repair to run again on the next launch — that is the supported
/// way to retry after a failure.
const ACL_REPAIR_MARKER: &str = "keychain-acl-repair-v1.done";

fn acl_repair_marker_path() -> std::path::PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("com.cxmail.app")
        .join(ACL_REPAIR_MARKER)
}

/// One-time repair of existing Keychain items so every CXMail binary can read
/// them without an authorization prompt (gotcha #31).
///
/// Runs **only in the signed app bundle**, which is the one process already
/// named in every item's ACL — so it reads each secret prompt-free, something
/// no shell script can do (`/usr/bin/security` is untrusted on nearly all of
/// them, so `find-generic-password -w` would fire one GUI dialog per item).
///
/// Delete-then-recreate is not a stylistic choice: the trusted-application list
/// can only be set through `SecKeychainItemCreateFromContent`'s `initialAccess`.
/// `SecKeychainItemSetAccess` needs the `change_acl` authorization, whose
/// trusted list is empty on every item we hold, so it always prompts for the
/// login password.
///
/// The delete→recreate window is the only point where a credential could go
/// missing. The value is held in memory across it and written back with the old
/// restrictive ACL if the recreate fails, so a failure costs prompts, not a
/// re-authentication.
pub fn repair_keychain_acls() -> Result<usize, AppError> {
    if !use_keychain() {
        return Ok(0);
    }
    // An unsigned or non-bundled build would mint cdhash-pinned ACL entries
    // that die on its next rebuild — strictly worse than leaving items alone.
    if macos_acl::trusted_binary_paths().is_empty() {
        return Ok(0);
    }
    let marker = acl_repair_marker_path();
    if marker.exists() {
        return Ok(0);
    }

    let keys = macos::list_account_keys()?;
    if keys.is_empty() {
        // Either a fresh install or an enumeration hiccup. Write no marker, so
        // a real run still happens once there is something to repair.
        return Ok(0);
    }

    let mut repaired = 0usize;
    let mut failed: Vec<String> = Vec::new();

    for key in &keys {
        let value = match macos::get_credential(key) {
            Ok(Some(v)) => v,
            Ok(None) => continue,
            Err(e) => {
                log::warn!("keychain ACL repair: cannot read {key}, leaving it alone: {e}");
                failed.push(key.clone());
                continue;
            }
        };

        if let Err(e) = macos::delete_credential(key) {
            log::warn!("keychain ACL repair: delete failed for {key}: {e}");
            failed.push(key.clone());
            continue;
        }

        if let Err(e) = macos_acl::create_with_shared_access(key, &value) {
            log::error!("keychain ACL repair: recreate failed for {key} ({e}); restoring");
            if let Err(e2) = macos::store_credential(key, &value) {
                log::error!(
                    "keychain ACL repair: RESTORE FAILED for {key}: {e2} \
                     — this credential must be re-authenticated"
                );
            }
            failed.push(key.clone());
            continue;
        }

        match macos::get_credential(key) {
            Ok(Some(v)) if v == value => repaired += 1,
            _ => {
                log::error!("keychain ACL repair: readback mismatch for {key}");
                failed.push(key.clone());
            }
        }
    }

    log::info!(
        "keychain ACL repair: {repaired}/{} item(s) now readable by every CXMail binary{}",
        keys.len(),
        if failed.is_empty() {
            String::new()
        } else {
            format!("; {} failed: {}", failed.len(), failed.join(", "))
        }
    );

    // Written even on partial failure: repeating a delete/recreate sweep over
    // live credentials on every launch is worse than a logged, retryable miss.
    if let Some(dir) = marker.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body = if failed.is_empty() {
        format!("repaired {repaired} item(s)\n")
    } else {
        format!("repaired {repaired} item(s)\nfailed: {}\n", failed.join(", "))
    };
    if let Err(e) = std::fs::write(&marker, body) {
        log::warn!("keychain ACL repair: could not write marker {marker:?}: {e}");
    }

    Ok(repaired)
}

/// Pure decision helper: given every file-store credential and the set of keys
/// already present in the Keychain, return the `(key, value)` pairs that still
/// need copying. Extracted so migration logic is unit-testable without touching
/// the real Keychain or the real `credentials.dat`.
fn plan_migration(
    file_creds: &[(String, String)],
    keychain_has: &HashSet<String>,
) -> Vec<(String, String)> {
    file_creds
        .iter()
        .filter(|(k, _)| !keychain_has.contains(k))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_that_cannot_see_the_keychain_says_so() {
        assert!(read_from_keychain_only("account-share:pairing").is_err());
        assert!(store_in_keychain_only("account-share:pairing", "x").is_err());
    }

    #[test]
    fn a_sign_in_counts_as_saved_only_if_it_is_what_will_be_read() {
        assert!(check_kept("new", Ok(Some("new".into()))).is_ok());
        for read in [Ok(Some("old".into())), Ok(None), Err(AppError::Keychain("locked".into()))] {
            assert!(check_kept("new", read).is_err());
        }
    }

    /// Two stores, and a sign-in must never count as saved while either still has
    /// an older one.
    #[test]
    fn a_new_sign_in_leaves_no_older_copy_anywhere() {
        use std::cell::RefCell;
        type Stores = (Option<&'static str>, Option<&'static str>);
        // Can the Keychain be changed, and can the file?
        let put = |stores: &RefCell<Stores>, value: &'static str, keychain: bool, file: bool| {
            let stuck = |can: bool| {
                can.then_some(()).ok_or_else(|| AppError::Keychain("locked".into()))
            };
            keep(
                value,
                || stuck(keychain).map(|()| stores.borrow_mut().0 = Some(value)),
                || Ok(stores.borrow().0.map(str::to_string)),
                || stuck(file).map(|()| stores.borrow_mut().1 = None),
                || stuck(file).map(|()| stores.borrow_mut().1 = Some(value)),
            )
        };
        for (before, keychain, saved, after) in [
            ((Some("old"), Some("old")), true, true, (Some("new"), None)),
            ((None, Some("old")), true, true, (Some("new"), None)),
            ((Some("old"), None), false, false, (Some("old"), None)),
            ((Some("old"), Some("old")), false, false, (Some("old"), Some("old"))),
            ((Some("new"), Some("old")), false, true, (Some("new"), None)),
            ((None, Some("old")), false, true, (None, Some("new"))),
        ] {
            let stores = RefCell::new(before);
            let result = put(&stores, "new", keychain, true);
            assert_eq!((result.is_ok(), *stores.borrow()), (saved, after), "{before:?} {keychain}");
        }
        // The file can't be changed. Not saved, and what is put back is back.
        for before in [(Some("old"), Some("old")), (Some("new"), Some("old"))] {
            let stores = RefCell::new(before);
            let keychain = before.0 == Some("old");
            assert!(put(&stores, "new", keychain, false).is_err(), "{before:?}");
            let _ = put(&stores, before.0.unwrap(), keychain, false);
            assert_eq!(*stores.borrow(), before);
        }
        // Not being able to look is no reason to use the file.
        let locked = || AppError::Keychain("locked".into());
        let none = || -> Result<(), AppError> { panic!("not now") };
        assert!(keep("new", || Err(locked()), || Err(locked()), none, none).is_err());
    }

    #[test]
    fn strict_read_keeps_storage_errors() {
        let err = || Err(AppError::Keychain("denied".into()));
        // Keychain first (signed app): an error stops, the file store is not
        // consulted as a fallback; a miss falls through.
        assert!(read_strict(true, err, || Ok(Some("on".into()))).is_err());
        assert_eq!(read_strict(true, || Ok(None), || Ok(Some("off".into()))).unwrap(), Some("off".into()));
        // File first (local tools): a file hit never touches the Keychain; a
        // miss reaches it and keeps its error.
        assert_eq!(read_strict(false, err, || Ok(Some("off".into()))).unwrap(), Some("off".into()));
        assert!(read_strict(false, err, || Ok(None)).is_err());
        assert!(read_strict(false, || Ok(None), || Err(AppError::Keychain("io".into()))).is_err());
    }

    #[test]
    fn is_bundle_path_true_for_signed_app_and_helper() {
        // The distributed, code-signed binaries run from inside the bundle.
        assert!(is_bundle_path("/Applications/cxmail.app/Contents/MacOS/cxmail"));
        assert!(is_bundle_path(
            "/Applications/cxmail.app/Contents/MacOS/cxmail-helper"
        ));
    }

    #[test]
    fn is_bundle_path_false_for_local_unsigned_binaries() {
        // These must use the file store — this is the exact regression that
        // broke the MCP when selection was gated on `debug_assertions`.
        assert!(!is_bundle_path(
            "/Users/x/Projects/cxmail/src-tauri/target/release/cxmail-mcp"
        ));
        assert!(!is_bundle_path(
            "/Users/x/Projects/cxmail/src-tauri/target/debug/deps/cxmail-1a2b3c"
        ));
        assert!(!is_bundle_path("/usr/local/bin/cxmail-mcp"));
    }

    #[test]
    fn plan_migration_copies_only_missing_keys() {
        let file = vec![
            ("gmail:a@x.com:access".to_string(), "tok_a".to_string()),
            ("gmail:a@x.com:refresh".to_string(), "ref_a".to_string()),
            ("gmail:b@x.com:access".to_string(), "tok_b".to_string()),
        ];
        let mut have = HashSet::new();
        have.insert("gmail:a@x.com:access".to_string()); // already in keychain
        let plan = plan_migration(&file, &have);
        assert_eq!(plan.len(), 2);
        assert!(plan.iter().any(|(k, _)| k == "gmail:a@x.com:refresh"));
        assert!(plan.iter().any(|(k, _)| k == "gmail:b@x.com:access"));
        assert!(!plan.iter().any(|(k, _)| k == "gmail:a@x.com:access"));
    }

    #[test]
    fn plan_migration_empty_when_all_present() {
        let file = vec![("k".to_string(), "v".to_string())];
        let mut have = HashSet::new();
        have.insert("k".to_string());
        assert!(plan_migration(&file, &have).is_empty());
    }

    #[test]
    fn plan_migration_copies_all_when_keychain_empty() {
        let file = vec![
            ("k1".to_string(), "v1".to_string()),
            ("k2".to_string(), "v2".to_string()),
        ];
        let plan = plan_migration(&file, &HashSet::new());
        assert_eq!(plan.len(), 2);
    }
}
