//! Shared launch and lifecycle for Main and named manual tabs.

mod admit;
mod attach;
pub(in crate::tui) mod history;
mod issued;
mod launch;

pub(in crate::tui) use issued::{ManualSpawn, ReadyManualSpawn};
mod lifecycle;
mod manual_set;
mod pending;
mod restore;
mod retire;

pub(in crate::tui) use history::MainHistoryState;
pub(in crate::tui) use launch::ManualLaunchTarget;
#[cfg(test)]
pub(in crate::tui) use manual_set::ManualSetIntent;
pub(in crate::tui) use retire::{MainRetireReason, MainRetirement};
