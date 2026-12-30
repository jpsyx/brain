//! Deferred UI changes remain tied to their original controller launch.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::agent::CancelToken;

use super::handle::Ownership;
use super::model::{LaunchState, SessionRole};
use super::schema::RecordError;

pub(super) enum Change {
    Title(String),
    ReleaseReservation,
}

struct Update {
    nonce: String,
    change: Change,
    cancel: CancelToken,
}

#[derive(Default)]
pub(super) struct Updates(Mutex<BTreeMap<String, Arc<Update>>>);

impl Ownership {
    pub(crate) fn defer_title(&self, nonce: &str, title: &str) {
        self.defer_update(nonce, Change::Title(title.to_owned()));
    }

    pub(crate) fn defer_reserved_main_release(&self, nonce: &str) {
        self.defer_update(nonce, Change::ReleaseReservation);
    }

    fn defer_update(&self, nonce: &str, change: Change) {
        let desired = Arc::new(Update {
            nonce: nonce.to_owned(),
            change,
            cancel: CancelToken::new(),
        });
        let mut pending = self
            .0
            .updates
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(previous) = pending.insert(nonce.to_owned(), desired) {
            previous.cancel.cancel();
        }
    }

    pub(crate) fn has_deferred_updates(&self) -> bool {
        self.has_abandoned()
            || !self
                .0
                .updates
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
    }

    pub(super) fn retry_updates(&self) -> Result<(), RecordError> {
        let pending: Vec<_> = self
            .0
            .updates
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for desired in pending {
            let completed = self.with_record(|record| {
                let Some(owner) = record.launch(&desired.nonce)? else {
                    return Ok(true);
                };
                let row = owner.launch;
                let applicable = match desired.change {
                    Change::Title(_) => {
                        row.role == SessionRole::Additional
                            && matches!(row.state, LaunchState::Spawning | LaunchState::Running)
                    }
                    Change::ReleaseReservation => {
                        row.role == SessionRole::Main && row.state == LaunchState::Reserved
                    }
                };
                if row.tui_id != self.tui_id() || !applicable {
                    return Ok(true);
                }
                record.apply_current(&row, &desired.change, || !desired.cancel.is_cancelled())
            })?;
            if completed {
                let mut pending = self
                    .0
                    .updates
                    .0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if pending
                    .get(&desired.nonce)
                    .is_some_and(|current| Arc::ptr_eq(current, &desired))
                {
                    pending.remove(&desired.nonce);
                }
            }
        }
        Ok(())
    }
}
