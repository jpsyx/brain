//! What a held run's last renewal gave, so a tick rarely writes it again.

use super::ReceiverRuntime;

/// The latest hold of one run's claim.
#[derive(Clone)]
pub(crate) struct LaunchHold {
    /// The run's claim owner, which no other run shares.
    pub(crate) owner: String,
    /// When the renewed claim ends. `None` once the claim is gone.
    pub(crate) expires_at_unix_ms: Option<u64>,
}

impl ReceiverRuntime {
    /// The latest hold of the run that claims as `owner`, if any.
    #[must_use]
    pub(crate) fn launch_hold(&self, owner: &str) -> Option<&LaunchHold> {
        self.launch_hold.as_ref().filter(|hold| hold.owner == owner)
    }

    pub(crate) fn note_launch_hold(&mut self, hold: LaunchHold) {
        self.launch_hold = Some(hold);
    }
}
