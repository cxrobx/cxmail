//! cxmail's mail engine. Depends on `cxmail-db`, never the reverse, and **not on tauri** (uses
//! [`cxmail_core::AppCtx`]). `email::idle` stays in the app crate for its Tauri-bound
//! notifications.

pub mod email;

// Re-exported at their historical paths so the 32 files under `email/` keep
// saying `crate::db::messages`, `crate::error::AppError`, `crate::keychain` and
// `crate::LockExt` unedited.
pub use cxmail_core::{error, keychain, secrets, LockExt};
pub use cxmail_db::db;
