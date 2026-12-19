//! Exact child exit observation decoupled from liveness-only booleans.

/// Observed process outcome for an interactive or background agent child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildExitObservation {
    /// Child process is still running.
    Running,
    /// Child process exit was directly observed with its exit success flag.
    Exited { success: bool },
    /// No child was spawned, or exit status could not be observed (never infer
    /// refusal or clean exit from `Unknown` alone).
    Unknown,
}

impl ChildExitObservation {
    #[must_use]
    pub const fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }
}
