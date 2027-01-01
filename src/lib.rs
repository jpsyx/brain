//! Library surface for `brain`. The binary at `src/main.rs` is the
//! user-facing entry point; this file exists so integration tests in
//! `tests/` can reach the pure modules (entry collection, path resolution,
//! render helpers) without going through argv or a TUI.
//!
//! `picker` and `menu` run a real ratatui frontend against `/dev/tty`, so
//! their *interactive* halves are not driven from tests; their pure logic
//! (matching, grouping, navigation) is covered by `#[cfg(test)]` units in
//! the modules themselves.

pub mod access;
pub mod actor;
pub mod agent;
pub mod capture_note;
pub mod clean;
pub mod cli;
pub mod clipboard;
pub mod command;
pub mod config;
pub mod confirm;
pub mod contacts;
pub mod entry;
pub mod env;
pub mod logging;
pub mod main_view;
pub mod manual_session;
pub mod migration;
pub mod open_target;
pub mod ownership;
pub mod paths;
pub mod personalization;
pub mod picker;
pub mod project;
pub mod pty_pane;
pub mod reindex;
pub mod render;
pub mod response_policy;
mod screen_text;
pub mod search;
pub mod server;
pub mod session;
pub mod settings;
pub mod share;
pub mod skill_session;
pub mod skills;
pub mod startup_migration;
pub mod state;
pub mod stats;
pub mod sync;
pub mod tasks;
pub mod test_leases;
pub mod theme;
mod tree;
pub mod tui;
pub mod users;
pub mod workspace;

mod sqlite_snapshot;
