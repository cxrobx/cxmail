//! MCP to app notifications over a Unix socket: one JSON [`Envelope`] line, re-emitted as
//! `mcp-activity`.
//! [`FETCH_MISSING`] is the one question, answered with a [`FetchOutcome`] line
//! ([`request_fetch`]).
//! Sender failures are swallowed and never become a tool error.
//! Filesystem permissions are the access control; only identifiers cross, and the app treats them
//! as a hint.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

/// The [`Envelope::kind`] that asks the app to sync mail it does not have yet
/// and answer when done. Carried in [`Envelope::fetch`].
pub const FETCH_MISSING: &str = "fetch-missing";

/// How long a client waits for the app's answer. Above the app's own limit
/// (`fetch_missing::LIMIT`), so the app is the one that gives up and says how
/// far it got.
pub const FETCH_REPLY_TIMEOUT: Duration = Duration::from_secs(30);

/// Socket at `dirs::data_dir()/com.cxmail.app/ipc.sock`, the same directory as `cxmail.db`,
/// resolved identically by both.
pub fn socket_path() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("com.cxmail.app")
        .join("ipc.sock")
}

/// Something missing from this Mac's cache to sync. Exactly one of `draft_id`, `message_id`, `code`
/// is set.
/// `account` and `folder` say where to look first; for an agent, `account` is the only place.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// A `cx-` short code (`mail::short_id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// An agent asked, not a person's click: a repeat of a request that just
    /// came back empty is answered from memory instead of syncing again.
    #[serde(default)]
    pub agent: bool,
    /// Finish checking every account instead of stopping at the first that has
    /// it. For a caller about to change the message: a second copy, or a second
    /// email with the same code, has to be seen first.
    #[serde(default)]
    pub every_account: bool,
}

/// What came of a [`FetchRequest`]. `found` means "it is in the database now";
/// the caller resolves it again from there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchOutcome {
    pub found: bool,
    /// The time limit ran out before every account had been checked.
    pub timed_out: bool,
    /// Accounts whose folders synced cleanly, of `total`.
    pub checked: u32,
    pub total: u32,
    /// Addresses of accounts that could not be reached.
    #[serde(default)]
    pub unreachable: Vec<String>,
}

/// One notification. A *hint to re-fetch from the DB*, never trusted content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    /// Schema version. Bump when the shape changes so readers can branch on it.
    pub v: u32,
    /// `"draft-created" | "draft-updated" | "email-mutated" | "calendar" |
    /// "calendar-approval-request" | "open-draft" | "open-message"`. The two
    /// `open-*` kinds are REQUESTS rather than hints: an agent asking the app
    /// to put that draft's compose window (MCP `open_draft`) or that received
    /// message (MCP `open_email`) on screen.
    pub kind: String,
    pub account_id: String,
    pub folder: String,
    /// The new / affected UID.
    pub uid: u32,
    /// `draft-updated` only: the UID the edit replaced (expunged). Lets an open
    /// compose modal match its current UID and then adopt `uid` (the fresh one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_uid: Option<u32>,
    /// Originating tool name, for debugging and toast text. Optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Correlates an approve-tier request with the in-app modal response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    /// [`FETCH_MISSING`] only: what to look for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch: Option<FetchRequest>,
}

impl Envelope {
    /// Construct a v1 envelope with no `old_uid` / `tool`.
    pub fn new(kind: &str, account_id: &str, folder: &str, uid: u32) -> Self {
        Self {
            v: 1,
            kind: kind.to_string(),
            account_id: account_id.to_string(),
            folder: folder.to_string(),
            uid,
            old_uid: None,
            tool: None,
            approval_id: None,
            fetch: None,
        }
    }

    /// The request form of [`FETCH_MISSING`].
    pub fn fetch_missing(request: FetchRequest) -> Self {
        let mut env = Self::new(FETCH_MISSING, "", "", 0);
        env.fetch = Some(request);
        env
    }

    /// Attach the replaced UID (for `draft-updated`).
    pub fn with_old_uid(mut self, old_uid: u32) -> Self {
        self.old_uid = Some(old_uid);
        self
    }

    /// Attach the originating tool name (for debugging / toast text).
    pub fn with_tool(mut self, tool: &str) -> Self {
        self.tool = Some(tool.to_string());
        self
    }

    pub fn with_approval_id(mut self, approval_id: &str) -> Self {
        self.approval_id = Some(approval_id.to_string());
        self
    }
}

/// Write one [`Envelope`] line, best-effort: all failures are swallowed. The 500 ms timeout covers
/// a stale socket
/// that nothing accepts.
pub async fn notify(env: &Envelope) {
    match deliver(env).await {
        Ok(()) => {}
        Err(DeliveryError::NotRunning(msg)) => log::debug!("mcp bridge: {msg}"),
        Err(DeliveryError::Broken(msg)) => log::warn!("mcp bridge: {msg}"),
    }
}

/// Why [`deliver`] did not hand the envelope over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryError {
    /// Nothing is listening on the socket: the app is not running (or another
    /// instance owns the socket and this one never bound it).
    NotRunning(String),
    /// The app accepted the connection but the write broke, or the envelope
    /// could not be serialized.
    Broken(String),
}

impl std::fmt::Display for DeliveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeliveryError::NotRunning(m) | DeliveryError::Broken(m) => f.write_str(m),
        }
    }
}

/// [`notify`] for callers that must know whether the app got the message — an
/// `open-draft` request is the whole point of its tool call, so "the app isn't
/// running" has to reach the caller instead of a debug log.
pub async fn deliver(env: &Envelope) -> Result<(), DeliveryError> {
    // Dropping the stream closes the connection; the app's reader sees EOF.
    send_line(&socket_path(), env).await.map(drop)
}

/// Ask the running app to sync a message it does not have yet, and wait for
/// its answer. The app does the syncing because it owns new-mail alerts: a
/// second process inserting the rows first would swallow them.
pub async fn request_fetch(request: FetchRequest) -> Result<FetchOutcome, DeliveryError> {
    request_fetch_at(&socket_path(), request, FETCH_REPLY_TIMEOUT).await
}

async fn request_fetch_at(
    path: &std::path::Path,
    request: FetchRequest,
    timeout: Duration,
) -> Result<FetchOutcome, DeliveryError> {
    let mut stream = send_line(path, &Envelope::fetch_missing(request)).await?;
    // Half-close: the app reads to EOF, then answers on the same connection.
    stream
        .shutdown()
        .await
        .map_err(|e| DeliveryError::Broken(format!("half-close failed: {e}")))?;
    let mut reply = Vec::new();
    tokio::time::timeout(timeout, stream.read_to_end(&mut reply))
        .await
        .map_err(|_| DeliveryError::Broken("CXMail did not answer in time".to_string()))?
        .map_err(|e| DeliveryError::Broken(format!("reading the answer failed: {e}")))?;
    if reply.is_empty() {
        return Err(DeliveryError::Broken(
            "the running CXMail is too old to fetch missing mail".to_string(),
        ));
    }
    serde_json::from_slice(&reply)
        .map_err(|e| DeliveryError::Broken(format!("unreadable answer: {e}")))
}

/// Connect and write one envelope line, handing back the open stream.
async fn send_line(path: &std::path::Path, env: &Envelope) -> Result<UnixStream, DeliveryError> {
    let mut payload = serde_json::to_vec(env)
        .map_err(|e| DeliveryError::Broken(format!("serialize failed: {e}")))?;
    payload.push(b'\n');

    let mut stream = match tokio::time::timeout(
        Duration::from_millis(500),
        UnixStream::connect(path),
    )
    .await
    {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            return Err(DeliveryError::NotRunning(format!(
                "connect {} failed (app not running?): {e}",
                path.display()
            )))
        }
        Err(_) => {
            return Err(DeliveryError::NotRunning(format!(
                "connect {} timed out",
                path.display()
            )))
        }
    };

    // The app accepted the connection but the handoff broke — worth surfacing
    // (unlike the benign "app not running" connect failure above).
    stream
        .write_all(&payload)
        .await
        .map_err(|e| DeliveryError::Broken(format!("write to app failed after connect: {e}")))?;
    stream
        .flush()
        .await
        .map_err(|e| DeliveryError::Broken(format!("flush to app failed after connect: {e}")))?;
    // INFO (not debug) so the positive delivery signal is visible in the MCP
    // stderr logs at the default `cxmail=info` filter — this is the line that
    // confirms an edit_draft notification actually reached a running app.
    log::info!(
        "mcp bridge: delivered {} (tool={:?}, uid={}, old_uid={:?}) to app",
        env.kind, env.tool, env.uid, env.old_uid
    );
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_roundtrip_draft_updated() {
        let env = Envelope::new("draft-updated", "acct-1", "Drafts", 123)
            .with_old_uid(100)
            .with_tool("edit_draft");
        let bytes = serde_json::to_vec(&env).unwrap();
        let parsed: Envelope = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(env, parsed);
        assert_eq!(parsed.old_uid, Some(100));
        assert_eq!(parsed.tool.as_deref(), Some("edit_draft"));
    }

    #[test]
    fn envelope_minimal_skips_optional_fields() {
        let env = Envelope::new("email-mutated", "acct-2", "INBOX", 7);
        let json = serde_json::to_string(&env).unwrap();
        // Optional fields are omitted from the wire form when None.
        assert!(!json.contains("old_uid"), "old_uid should be skipped: {json}");
        assert!(!json.contains("\"tool\""), "tool should be skipped: {json}");
        let parsed: Envelope = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.old_uid, None);
        assert_eq!(parsed.tool, None);
        assert_eq!(parsed.v, 1);
    }

    #[test]
    fn envelope_roundtrip_calendar_approval() {
        let env = Envelope::new("calendar-approval-request", "acct-1", "primary", 42)
            .with_tool("send_calendar_invites")
            .with_approval_id("approval-123");
        let bytes = serde_json::to_vec(&env).unwrap();
        let parsed: Envelope = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed, env);
        assert_eq!(parsed.approval_id.as_deref(), Some("approval-123"));
    }

    #[test]
    fn envelope_tolerates_trailing_newline() {
        let env = Envelope::new("draft-created", "a", "Drafts", 5);
        let mut bytes = serde_json::to_vec(&env).unwrap();
        bytes.push(b'\n');
        // serde_json treats the trailing newline as ignorable whitespace.
        let parsed: Envelope = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed, env);
    }

    #[test]
    fn envelope_ignores_unknown_fields_forward_compat() {
        // A future sender adding fields must not break an older reader.
        let json = r#"{"v":2,"kind":"draft-created","account_id":"a","folder":"Drafts","uid":5,"future_field":true}"#;
        let parsed: Envelope = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.uid, 5);
        assert_eq!(parsed.v, 2);
    }

    /// Serve one connection the way the app does: read to EOF, maybe answer.
    fn serve_once(answer: Option<&'static str>) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "cxm-{}-{}.sock",
            std::process::id(),
            answer.map_or(0, str::len)
        ));
        let _ = std::fs::remove_file(&path);
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            let env: Envelope = serde_json::from_slice(&buf).unwrap();
            assert_eq!(env.kind, FETCH_MISSING);
            assert_eq!(env.fetch.unwrap().code.as_deref(), Some("cx-7k3qf2a"));
            if let Some(answer) = answer {
                s.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        path
    }

    fn code_request() -> FetchRequest {
        FetchRequest { code: Some("cx-7k3qf2a".into()), agent: true, ..Default::default() }
    }

    #[tokio::test]
    async fn a_fetch_request_gets_the_apps_answer() {
        let path = serve_once(Some(
            r#"{"found":true,"timed_out":false,"checked":2,"total":3,"unreachable":["a@x.example"]}"#,
        ));
        let out = request_fetch_at(&path, code_request(), Duration::from_secs(5)).await.unwrap();
        assert!(out.found && out.checked == 2 && out.total == 3);
        assert_eq!(out.unreachable, ["a@x.example"]);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn an_older_app_and_no_app_are_told_apart() {
        let path = serve_once(None);
        let err = request_fetch_at(&path, code_request(), Duration::from_secs(5)).await;
        assert!(matches!(err, Err(DeliveryError::Broken(m)) if m.contains("too old")));
        let _ = std::fs::remove_file(&path);
        let err = request_fetch_at(&path, code_request(), Duration::from_secs(5)).await;
        assert!(matches!(err, Err(DeliveryError::NotRunning(_))));
    }

    #[test]
    fn socket_path_ends_with_expected_segments() {
        let p = socket_path();
        assert!(p.ends_with("com.cxmail.app/ipc.sock"), "got {:?}", p);
    }
}
