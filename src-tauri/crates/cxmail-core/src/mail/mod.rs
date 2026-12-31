//! The dependency-light half of the mail domain: pure functions and serde shapes, no network. It
//! sits below
//! `cxmail-db`, which needs it, to avoid an import cycle between `db` and `email`. `cxmail-email`
//! re-exports each module under its historical path.

pub mod dashes;
pub mod date;
pub mod detect_events;
pub mod gcal_dto;
pub mod message_id;
pub mod needs_you;
pub mod short_id;
pub mod text;
pub mod triage;
pub mod weekdays;
