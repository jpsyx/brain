//! Bounded retention for canceled/unfinished preparation workers and unstopped
//! failed-shutdown controllers until confirmed exit (Task 7 + D48 M2-F4).

use std::thread::JoinHandle;

use crate::agent::{AgentController, SessionScope};
use crate::manual_session::{ManualSessionId, ManualSessionRecord};
use crate::tui::model::SessionTabId;
use crate::tui::state::PendingLaunchTarget;

/// Maximum number of retired unfinished worker threads retained before applying
/// backpressure on new background preparations.
pub(crate) const MAX_RETIRED_WORKERS: usize = 32;

/// Holds canceled or post-send unfinished `JoinHandle`s and drains them without
/// blocking the TUI event loop.
#[derive(Default)]
pub(crate) struct RetiredWorkers {
    handles: Vec<JoinHandle<()>>,
}

impl RetiredWorkers {
    pub(crate) fn push(&mut self, handle: JoinHandle<()>) {
        if handle.is_finished() {
            let _ = handle.join();
            return;
        }
        self.handles.push(handle);
    }

    pub(crate) fn drain_finished(&mut self) {
        let mut remaining = Vec::with_capacity(self.handles.len());
        for handle in self.handles.drain(..) {
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                remaining.push(handle);
            }
        }
        self.handles = remaining;
    }

    #[must_use]
    pub(crate) fn is_full(&self) -> bool {
        self.handles.len() >= MAX_RETIRED_WORKERS
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.handles.len()
    }
}

/// Exact DB registration mutation to undo once a failed post-spawn controller
/// confirms child exit (H2: distinguishes fresh creation from unmapped recency
/// attachment and saved-mapping reuse).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ManualCleanupKind {
    FreshMain,
    FreshAdditional,
    AttachedResumed,
    SavedClaimedOrReplaced,
    /// Reserved Main reopened through its existing reservation. The attempt
    /// claimed nothing, so the reservation's native lock stays until TUI quit.
    ReservedReuse {
        original: Box<crate::state::MainReservation>,
        stopped_nonce: Option<String>,
    },
}

/// Deferred DB cleanup for a manual launch whose post-spawn `recheck_fast`
/// failed and `controller.shutdown()` also failed (D48 M2-F4).
pub(crate) struct DeferredManualCleanup {
    pub(crate) binding: crate::agent::IssuedBinding,
    pub(crate) generation: u64,
    pub(crate) handle: crate::tui::model::SessionHandle,
    pub(crate) record: ManualSessionRecord,
    pub(crate) pid: i32,
    pub(crate) scope: SessionScope,
    pub(crate) kind: ManualCleanupKind,
}

/// One unstopped controller retained on `BrainPanelState` so its exclusive
/// `owner.lock` bundle and DB registration remain fenced until `shutdown()`
/// confirms child exit.
pub(crate) struct RetainedFailedController {
    pub(crate) target: PendingLaunchTarget,
    pub(crate) controller: AgentController,
    pub(crate) manual_cleanup: Option<DeferredManualCleanup>,
    pub(crate) skill_cleanup: Option<crate::tui::app_skill_session::SkillCleanup>,
}

/// DB cleanup action to run once an Additional manual session's controller
/// stops cleanly or when a transient SQLite failure clears on retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdditionalRetireKind {
    KeepTab,
    /// Interactive explicit close / normal exit: delete mapping and unlock.
    Close,
    /// Bulk preserve or failed startup release: unlock while keeping mapping.
    Release,
}

/// Deferred DB cleanup and closing-tab settlement for an Additional manual
/// session whose shutdown or SQLite cleanup did not finish immediately.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeferredAdditionalRetire {
    pub(crate) tab_id: SessionTabId,
    pub(crate) manual_id: ManualSessionId,
    pub(crate) kind: AdditionalRetireKind,
}
