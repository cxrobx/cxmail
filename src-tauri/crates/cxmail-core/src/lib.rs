//! Everything here is a leaf: never depend on `cxmail-db`, `cxmail-email`, `cxmail-mcp` or the app,
//! so all four can depend on it (notably [`error::AppError`]).

pub mod agent_mode;
pub mod bridge;
pub mod campaigns;
pub mod error;
pub mod events;
pub mod keychain;
pub mod mail;
pub mod secrets;

pub use error::AppError;
pub use events::{AppCtx, EventSink, NoopSink};

use std::sync::{Mutex, MutexGuard};

/// Extension trait for safe mutex locking that tolerates poisoned mutexes.
/// In a desktop app, a poisoned mutex (from a panicked thread) should not
/// cascade-crash the entire application.
pub trait LockExt<T> {
    fn safe_lock(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn safe_lock(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}
