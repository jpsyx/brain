//! The slow half of the palette's **Clear a stuck session**. The event loop
//! only polls it.

use std::sync::{
    Arc,
    mpsc::{Receiver, TryRecvError},
};

use super::worker::{in_background, reap_workspace_locks};
use crate::ownership::handle::Ownership;
use crate::ownership::release::{Reason, Released, StuckSession};
use crate::workspace::WorkspaceContext;

/// What a worker brought back.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ClearStep {
    Found(Vec<StuckSession>),
    Done(Released),
    Failed(String),
}

#[derive(Default)]
pub(crate) struct Clearing {
    /// At most one search or clear at a time.
    worker: Option<Receiver<ClearStep>>,
    /// Whether a key came after the person's last command or choice. It was not
    /// meant for a picker that nobody has seen yet.
    pub(crate) key_pressed: bool,
    /// The error banner that this command left.
    pub(crate) banner: Option<String>,
}

impl Clearing {
    /// Look for stuck sessions. Does nothing while another step runs.
    pub(super) fn find(&mut self, ownership: Option<&Ownership>) {
        self.start(ownership, |ownership| {
            ownership.home().stuck().map(ClearStep::Found)
        });
    }

    /// Clear the session that the person chose. Only the row of a running agent
    /// says that choosing it stops the agent, so only that row is an agreement.
    pub(super) fn clear(
        &mut self,
        ownership: Option<&Ownership>,
        workspace: &Arc<WorkspaceContext>,
        session: StuckSession,
    ) {
        let workspace = Arc::clone(workspace);
        self.start(ownership, move |ownership| {
            let agreed = session.reason == Reason::AgentRunning;
            let released = ownership.home().release(&session.target, &mut |_| agreed)?;
            if released == Released::Cleared
                && let Err(error) = reap_workspace_locks(&workspace, Some(ownership))
            {
                crate::logging::log(format!("locks were not freed after palette clear: {error:#}"));
                return Ok(ClearStep::Failed(
                    "Brain could not check the workspace session locks. Try opening the conversation again."
                        .into(),
                ));
            }
            Ok(ClearStep::Done(released))
        });
    }

    fn start(
        &mut self,
        ownership: Option<&Ownership>,
        step: impl FnOnce(&Ownership) -> Result<ClearStep, crate::ownership::schema::RecordError>
        + Send
        + 'static,
    ) {
        if self.worker.is_some() {
            return;
        }
        let ownership = ownership.cloned();
        self.worker = Some(in_background("brain-ownership-clear", move || {
            let Some(ownership) = ownership else {
                return ClearStep::Found(Vec::new());
            };
            step(&ownership).unwrap_or_else(|error| {
                crate::logging::log(format!("clearing a stuck session failed: {error:?}"));
                ClearStep::Failed(error.to_string())
            })
        }));
    }

    pub(super) fn poll(&mut self) -> Option<ClearStep> {
        let step = match self.worker.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                ClearStep::Failed("Brain could not look for stuck sessions. Try again.".to_owned())
            }
            Ok(step) => step,
        };
        self.worker = None;
        Some(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::model::SessionRole;
    use crate::ownership::test_support as owned;

    fn wait(clearing: &mut Clearing) -> ClearStep {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            assert!(std::time::Instant::now() < deadline, "timed out");
            if let Some(step) = clearing.poll() {
                return step;
            }
            std::thread::yield_now();
        }
    }

    #[test]
    fn it_finds_a_stuck_session_and_clears_the_chosen_one() {
        let home = tempfile::tempdir().unwrap();
        let workspace = super::super::test_support::workspace(home.path());
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let mut lease = owned::ended(home.path(), "family")
            .claim(owned::identity("one", "a", SessionRole::Main))
            .unwrap();
        let agent = owned::Guarded::start(home.path(), &mut lease, "one");

        let mut clearing = Clearing::default();
        assert_eq!(clearing.poll(), None);
        clearing.find(Some(&mine));
        let ClearStep::Found(found) = wait(&mut clearing) else {
            panic!("expected a list");
        };
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].address, "codex a");
        assert!(agent.is_running());

        // Its row did not say that choosing it stops an agent.
        let mut unsaid = found[0].clone();
        unsaid.reason = Reason::Unknown;
        clearing.clear(Some(&mine), &workspace, unsaid);
        assert_eq!(wait(&mut clearing), ClearStep::Done(Released::Declined));
        assert!(agent.is_running());

        clearing.clear(Some(&mine), &workspace, found[0].clone());
        assert_eq!(wait(&mut clearing), ClearStep::Done(Released::Cleared));
        assert!(!agent.is_running());
        clearing.find(Some(&mine));
        assert_eq!(wait(&mut clearing), ClearStep::Found(Vec::new()));
    }
}
