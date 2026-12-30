//! What happens to a launch that may not have the conversation it is in.

use std::collections::HashSet;
use std::sync::{
    Arc,
    mpsc::{Receiver, TryRecvError},
};

use crate::agent::{AgentError, WatchedLaunch};
use crate::ownership::handle::Ownership;
use crate::ownership::service::RefusalVerdict;
use crate::workspace::WorkspaceContext;

/// Why Brain stops an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stop {
    OpenElsewhere {
        workspace: String,
        title: String,
    },
    /// A dead TUI's agent had it, and is stopped now.
    LeftBehind,
    /// Its owner ended before Brain looked.
    FreeNow,
    WorkspaceLocksUnavailable,
    Protected {
        address: String,
    },
    /// The ownership record could not be used.
    Unprotected,
}

impl Stop {
    /// `reopens`: the tab has an earlier conversation to go back to.
    pub(crate) fn text(&self, reopens: bool) -> String {
        let why = match self {
            Self::OpenElsewhere { workspace, title } => AgentError::ConversationOpen {
                workspace: workspace.clone(),
                title: title.clone(),
            }
            .to_string(),
            Self::LeftBehind => {
                "This conversation was left behind by a TUI that ended. It is free now.".to_owned()
            }
            Self::FreeNow => "This conversation is free now.".to_owned(),
            Self::WorkspaceLocksUnavailable => {
                "Brain could not check the workspace session locks, so the switch stopped."
                    .to_owned()
            }
            Self::Protected { address } => AgentError::ConversationProtected {
                address: address.clone(),
                restart: false,
            }
            .to_string(),
            Self::Unprotected => {
                "Brain could not protect this conversation, so it was stopped.".to_owned()
            }
        };
        let next = match self {
            _ if !reopens => "Press Ctrl+X to close.",
            Self::LeftBehind | Self::FreeNow => {
                "Reopen the previous conversation, then switch again."
            }
            _ => "Press Enter to reopen the previous conversation, or Ctrl+X to close.",
        };
        format!("{why} {next}")
    }
}

/// A record-checked refusal remains tied to the exact report and tab generation.
pub(super) struct CheckedStop {
    pub(super) handle: crate::tui::model::SessionHandle,
    pub(super) launch: WatchedLaunch,
    pub(super) report: crate::agent::Refusal,
    pub(super) reason: Stop,
}

fn judge(
    ownership: &Ownership,
    launch: &WatchedLaunch,
    reap_locks: impl FnOnce() -> Result<(), super::worker::WorkspaceLockError>,
) -> Option<(crate::agent::Refusal, Stop)> {
    let report = launch.refusal()?;
    let bound = launch.bound();
    let completed = bound.as_ref().is_some_and(|receipt| {
        let superseded = if report.binding_failed {
            report
                .previous_revision
                .is_none_or(|revision| receipt.revision > revision)
                && report.revision.is_none_or(|revision| {
                    receipt.revision > revision
                        || (receipt.revision == revision
                            && receipt.conversation == report.conversation)
                })
        } else {
            receipt.conversation == report.conversation
        };
        superseded && ownership.binding_is_current(receipt).unwrap_or(false)
    });
    if completed {
        launch.forget(&report);
        return None;
    }
    let result = ownership.judge_refusal(&launch.nonce, &report.conversation);
    let reap_failure = if matches!(
        result,
        Ok(RefusalVerdict::LeftBehind | RefusalVerdict::FreeNow)
    ) {
        reap_locks().err()
    } else {
        None
    };
    if launch.refusal().as_ref() != Some(&report) || launch.bound() != bound {
        return None;
    }
    if let Some(error) = reap_failure {
        crate::logging::log(format!(
            "locks were not freed after a refused switch: {error}"
        ));
        return Some((report, Stop::WorkspaceLocksUnavailable));
    }
    let stop = match result {
        Ok(RefusalVerdict::Ours) => Stop::Unprotected,
        Ok(RefusalVerdict::OpenElsewhere { workspace, title }) => {
            Stop::OpenElsewhere { workspace, title }
        }
        Ok(RefusalVerdict::LeftBehind) => Stop::LeftBehind,
        Ok(RefusalVerdict::FreeNow) if report.unavailable => Stop::Unprotected,
        Ok(RefusalVerdict::FreeNow) => Stop::FreeNow,
        Ok(RefusalVerdict::Protected) => Stop::Protected {
            address: format!(
                "{} {}",
                report.conversation.frontend.as_str(),
                report.conversation.native_id
            ),
        },
        Err(error) => {
            crate::logging::log(format!("ownership refusal was not checked: {error:?}"));
            Stop::Unprotected
        }
    };
    Some((report, stop))
}

type PendingJudgment = (
    crate::tui::model::SessionHandle,
    WatchedLaunch,
    Receiver<Option<(crate::agent::Refusal, Stop)>>,
);

#[derive(Default)]
pub(super) struct Refusals {
    judging: Vec<PendingJudgment>,
    stopped: HashSet<String>,
}

impl Refusals {
    pub(super) fn accepted(&mut self, launch: &WatchedLaunch) {
        self.stopped.insert(launch.nonce.clone());
    }

    pub(super) fn poll(
        &mut self,
        ownership: Option<&Ownership>,
        workspace: &Arc<WorkspaceContext>,
        launches: &[(crate::tui::model::SessionHandle, WatchedLaunch)],
    ) -> Vec<CheckedStop> {
        self.stopped
            .retain(|nonce| launches.iter().any(|(_, launch)| &launch.nonce == nonce));
        if let Some(ownership) = ownership {
            for (handle, launch) in launches {
                if self.stopped.contains(&launch.nonce)
                    || self.judging.iter().any(|(_, found, _)| found == launch)
                    || !launch.was_refused()
                {
                    continue;
                }
                let mine = ownership.clone();
                let found = launch.clone();
                let workspace = Arc::clone(workspace);
                self.judging.push((
                    *handle,
                    launch.clone(),
                    super::worker::in_background("brain-ownership-refusal", move || {
                        judge(&mine, &found, || {
                            super::worker::reap_workspace_locks(&workspace, Some(&mine))
                        })
                    }),
                ));
            }
        }
        let mut stops = Vec::new();
        self.judging.retain(|(handle, launch, worker)| {
            let result = match worker.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => {
                    return false;
                }
                Ok(result) => result,
            };
            if let Some((report, reason)) = result
                && launches
                    .iter()
                    .any(|(current, found)| current == handle && found == launch)
                && launch.still_refused(&report)
            {
                stops.push(CheckedStop {
                    handle: *handle,
                    launch: launch.clone(),
                    report,
                    reason,
                });
            }
            false
        });
        stops
    }
}

#[cfg(test)]
mod tests;
