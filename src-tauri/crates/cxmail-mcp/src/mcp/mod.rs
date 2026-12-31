// The socket notifier lives in `cxmail-core` because the APP consumes it too, and shouldn't depend
// on the MCP
// crate.
pub use cxmail_core::bridge;

pub mod codes;
pub mod message_links;
pub mod server;
pub mod untrusted;
