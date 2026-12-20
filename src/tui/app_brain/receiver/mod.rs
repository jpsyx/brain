//! Receiver work owned by the main brain controller.

mod active;
mod admission;
mod answer_cleanup;
mod artifact;
mod attachment_dispatch;
mod cleanup;
mod control;
mod diag;
pub(in crate::tui::app_brain) mod diagnostic;
mod dispatch;
mod launch;
mod launch_effects;
mod ownership;
pub(in crate::tui) mod preparation;
mod recovery;
mod recovery_launch;
mod resume;
mod shutdown;
