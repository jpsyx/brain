//! Slow stale-owner proof followed by a short, revalidated cleanup transaction.

use anyhow::Result;

use crate::state::{Db, ReceiverReconciliationEffect};

impl Db {
    /// Run only off the event loop. Ownership probes finish before the workspace
    /// write transaction, which fences the exact registration and file effects.
    pub(crate) fn cleanup_stale_receiver_registration(
        &self,
        effect: &ReceiverReconciliationEffect,
        now_unix_ms: u64,
        cleanup: impl FnOnce() -> Result<bool>,
    ) -> Result<bool> {
        let version = self.receiver_cleanup_data_version()?;
        if !self.receiver_cleanup_registration_is_stale(effect)? {
            return Ok(false);
        }
        let (Some(instance), Some(session)) =
            (effect.cleanup_instance(), effect.cleanup_session_id())
        else {
            return Ok(false);
        };
        self.acknowledge_receiver_cleanup_after(
            effect.job_id(),
            effect.token(),
            (instance, session),
            now_unix_ms,
            || {
                // Any intervening workspace commit invalidates the sampled
                // registration, including same-instance PID or native rotation.
                if self.receiver_cleanup_data_version()? != version {
                    return Ok(false);
                }
                cleanup()
            },
        )
    }

    fn receiver_cleanup_data_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA data_version", [], |row| row.get(0))?)
    }
}
