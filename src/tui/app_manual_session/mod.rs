//! Shared launch and lifecycle for the permanent Main and named manual tabs.

mod admit;
mod attach;
mod launch;
mod lifecycle;
mod pending;
mod restore;

pub(in crate::tui) use launch::ManualLaunchTarget;
