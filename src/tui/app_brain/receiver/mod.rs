//! Receiver work owned by the main brain controller.

mod active;
mod admission;
mod answer_cleanup;
mod artifact;
mod attachment_dispatch;
mod cancel;
mod cancel_issued;
mod cancel_spawned_recovery;
mod cleanup;

#[allow(unused_imports)] // Wired into key/palette Close in Task 19.
pub(crate) use cancel::ReceiverCloseOutcome;
mod control;
mod diag;
pub(in crate::tui::app_brain) mod diagnostic;
mod dispatch;
mod hold;
mod launch;
mod launch_effects;
mod ownership;
pub(in crate::tui) mod preparation;
mod recovery;
mod recovery_launch;
mod resume;
mod shutdown;
