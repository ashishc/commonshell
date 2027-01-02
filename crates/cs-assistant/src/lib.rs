//! CSPA, the Commonshell personal assistant: one window that keeps the
//! person's projects moving. See `docs/cspa-design.md`.
//!
//! - [`gate`]: what a worker may do without the person (`cs gate`).
//! - [`engine`]: the loop that keeps workers going, and notifications.
//! - [`chat`]: what the person types, and the window's calls.
//! - [`store`]: the records, in `assistant.db` on this Mac.
pub mod chat;
pub mod engine;
pub mod gate;
pub mod prompts;
pub mod shell;
pub mod store;
