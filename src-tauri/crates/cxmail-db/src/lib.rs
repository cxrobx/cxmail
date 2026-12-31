//! cxmail's database layer, deliberately Tauri-free. It sits above `cxmail-core` and below
//! `cxmail-email`;
//! `db` never calls into `email`.

pub mod db;

// Re-exported at their historical paths so the 29 files under `db/` keep saying
// `crate::error::AppError` and `crate::keychain::get_credential` verbatim. The
// move stays a move; none of them needed editing for the extraction itself.
pub use cxmail_core::{error, keychain, LockExt};
