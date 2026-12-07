//! Focused command handlers and top-level dispatch.

pub mod backlog;
pub mod configuration;
pub mod contacts;
pub mod dispatch;
pub mod logs;
pub mod project;
pub mod reindex;
pub mod search;
pub mod server;
pub mod share;
pub mod stats;
pub mod sync;
pub mod tasks;
pub mod triage;
pub mod users;
pub mod workspace;

pub(crate) use configuration::prompt_tty_line;
