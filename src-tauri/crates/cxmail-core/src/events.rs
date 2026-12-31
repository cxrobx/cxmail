//! Event emission without Tauri: `email` modules take `&dyn EventSink` so the email crate doesn't
//! drag in Tauri.
//! The helper and MCP pass [`NoopSink`].

/// Fire-and-forget UI notification. Implementations must not block or panic; callers drop the
/// outcome.
pub trait EventSink: Send + Sync + 'static {
    fn emit_json(&self, event: &str, payload: serde_json::Value);
}

/// Discards every event. For binaries with no frontend, and for tests.
pub struct NoopSink;

impl EventSink for NoopSink {
    fn emit_json(&self, _event: &str, _payload: serde_json::Value) {}
}

/// Convenience for the several call sites that emit a `Serialize` struct rather
/// than a `json!` literal. A payload that cannot be serialized becomes `null`
/// rather than a panic — this channel is advisory, not load-bearing.
pub fn to_payload<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
}

/// What `email::oauth2` and `email::gcal_invite` need instead of an `AppHandle` (events and the
/// database),
/// cloneable and `'static` since both run detached.
#[derive(Clone)]
pub struct AppCtx {
    events: std::sync::Arc<dyn EventSink>,
    db: std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>,
}

impl AppCtx {
    pub fn new(
        events: std::sync::Arc<dyn EventSink>,
        db: std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>,
    ) -> Self {
        Self { events, db }
    }

    /// The shared connection. Callers lock it with `LockExt::safe_lock` exactly
    /// as they did through `AppState`.
    pub fn db(&self) -> &std::sync::Mutex<rusqlite::Connection> {
        &self.db
    }

    pub fn emit(&self, event: &str, payload: serde_json::Value) {
        self.events.emit_json(event, payload);
    }

    /// Emit a `Serialize` payload. Unserializable values become `null` rather
    /// than a panic — this channel is advisory.
    pub fn emit_value<T: serde::Serialize>(&self, event: &str, payload: &T) {
        self.events.emit_json(event, to_payload(payload));
    }
}
