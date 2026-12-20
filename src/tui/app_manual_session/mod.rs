//! Shared launch and lifecycle for Main and named manual tabs.

mod admit;
mod attach;
pub(in crate::tui) mod history;
mod launch;
mod lifecycle;
mod pending;
mod restore;
mod retire;

pub(in crate::tui) use history::MainHistoryState;
pub(in crate::tui) use launch::ManualLaunchTarget;
pub(in crate::tui) use retire::MainRetireReason;
