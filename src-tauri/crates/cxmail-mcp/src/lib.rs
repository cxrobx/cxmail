//! cxmail's MCP server — the tool surface an AI agent drives the mailbox
//! through.
//!
//! Lib-only. The `cxmail-mcp` *binary* stays in the app package (see this
//! crate's Cargo.toml for why), and `bin/mcp.rs` reaches this code through
//! `cxmail_lib::mcp::server`, which the app re-exports.

pub mod mcp;
/// Human-only desktop Outbox controls for CXMail Remote.
pub mod outbox;
/// Send a reviewed draft for CXMail Remote. Deliberately not an MCP tool.
pub mod remote_send;
/// Human-only campaign review & control for CXMail Remote. Deliberately not MCP tools.
pub mod remote_campaigns;
pub mod risk_eval;
/// Agent-proposed scheduled sends. Proposing is an MCP tool; approving is not.
pub mod send_proposals;

// Re-exported at their historical paths so `server.rs` keeps saying
// `crate::db::messages`, `crate::email::smtp` and `crate::error::AppError`.
pub use cxmail_core::{error, keychain, secrets, LockExt};
pub use cxmail_db::db;
pub use cxmail_email::email;
