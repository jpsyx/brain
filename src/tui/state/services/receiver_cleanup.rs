//! Absent receiver cleanup owns its exact context until its worker settles.

use crate::agent::{AgentError, CancelToken, PendingLaunch};
use crate::ownership::handle::Ownership;
use crate::state::{Db, ReceiverReconciliationEffect};
use crate::workspace::CommandContext;

use super::AppServices;

#[derive(Default)]
pub(super) struct ReceiverCleanupWork {
    pending: Option<PendingLaunch<()>>,
}

impl AppServices {
    /// One worker at a time, including a cancelled worker that has not settled.
    pub(crate) fn poll_receiver_absent_cleanup(&mut self) -> bool {
        let Some(pending) = &mut self.receiver_cleanup.pending else {
            return false;
        };
        let Some(outcome) = pending.try_poll() else {
            return true;
        };
        if outcome.is_err() {
            crate::logging::log("receiver absent cleanup worker ended without a result");
        }
        self.receiver_cleanup.pending = None;
        false
    }

    pub(crate) fn cancel_receiver_absent_cleanup(&self) {
        if let Some(pending) = &self.receiver_cleanup.pending {
            pending.cancel();
        }
    }

    pub(crate) fn start_receiver_absent_cleanup(
        &mut self,
        command: CommandContext,
        ownership: Option<Ownership>,
        effect: ReceiverReconciliationEffect,
        now_unix_ms: u64,
    ) {
        if self.receiver_cleanup.pending.is_some() {
            return;
        }
        self.receiver_cleanup.pending = Some(PendingLaunch::spawn(
            0,
            CancelToken::new(),
            move |cancel| {
                let result = cleanup(&command, ownership, &effect, now_unix_ms, &cancel);
                if let Err(error) = result {
                    crate::logging::log(format!(
                        "receiver recovery cleanup incomplete job={} boundary=worker detail={error:#}",
                        effect.job_id()
                    ));
                    return Err(AgentError::ContextMismatch);
                }
                Ok(())
            },
        ));
    }
}

fn cleanup(
    command: &CommandContext,
    ownership: Option<Ownership>,
    effect: &ReceiverReconciliationEffect,
    now_unix_ms: u64,
    cancel: &CancelToken,
) -> anyhow::Result<()> {
    if cancel.is_cancelled() {
        return Ok(());
    }
    let Some(instance) = effect.cleanup_instance() else {
        return Ok(());
    };
    let db = Db::open(&command.workspace)?.with_ownership(ownership);
    db.cleanup_stale_receiver_registration(effect, now_unix_ms, || {
        if cancel.is_cancelled() {
            return Ok(false);
        }
        for relative in [
            format!("responses/{instance}.json"),
            format!("receiver-observations/{instance}.json"),
            format!("receiver-observations/{instance}.json.lock"),
        ] {
            crate::workspace::remove_regular_file_beneath(
                command.workspace.paths().cache_dir(),
                std::path::Path::new(&relative),
            )?;
        }
        Ok(true)
    })?;
    Ok(())
}
