use anyhow::Result;
#[cfg(test)]
use anyhow::anyhow;

use crate::agent::AgentController;
#[cfg(test)]
use crate::state::ReceiverLaunchRetryOutcome;
use crate::tui::receiver::{ReceiverSessionRegistration, ReceiverSessionStore};

pub(crate) fn cleanup_receiver_launch<Store: ReceiverSessionStore>(
    registration: Option<ReceiverSessionRegistration<'_, Store>>,
    controller: &mut AgentController,
) -> Result<()> {
    let controller_error = controller.shutdown().err();
    if controller_error.is_some() || controller.has_pending_cleanup() {
        // Never release session/registration authority while shutdown or bundle
        // revocation is still unconfirmed; commit prevents Drop from releasing.
        let _ = registration.map(ReceiverSessionRegistration::commit);
        return Err(controller_error.map_or_else(
            || anyhow::anyhow!("receiver controller still has pending cleanup after shutdown"),
            anyhow::Error::new,
        ));
    }
    let session_error = registration
        .map(ReceiverSessionRegistration::cleanup)
        .and_then(Result::err);

    session_error.map_or(Ok(()), Err)
}

#[cfg(test)]
pub(crate) fn rollback_receiver_launch<Store: ReceiverSessionStore>(
    registration: Option<ReceiverSessionRegistration<'_, Store>>,
    controller: &mut AgentController,
    retry: impl FnOnce() -> Result<Option<ReceiverLaunchRetryOutcome>>,
) -> Result<ReceiverLaunchRetryOutcome> {
    let controller_error = controller.shutdown().err();
    let session_error = registration
        .map(ReceiverSessionRegistration::cleanup)
        .and_then(Result::err);
    let retry_result = retry().and_then(|outcome| {
        outcome.ok_or_else(|| anyhow!("receiver launch claim ownership was lost"))
    });

    if let Some(controller_error) = controller_error {
        let mut error = anyhow::Error::new(controller_error);
        if let Some(session_error) = session_error.as_ref() {
            error = error.context(format!(
                "receiver session cleanup also failed: {session_error:#}"
            ));
        }
        if let Err(retry_error) = &retry_result {
            error = error.context(format!(
                "receiver retry recording also failed: {retry_error:#}"
            ));
        }
        return Err(error);
    }
    if let Some(session_error) = session_error {
        return match retry_result {
            Ok(_) => Err(session_error),
            Err(retry_error) => Err(session_error.context(format!(
                "receiver retry recording also failed: {retry_error:#}"
            ))),
        };
    }
    retry_result
}
