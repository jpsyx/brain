//! Startup health and refused native IDs shared by manual sessions.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::agent::ChildExitObservation;

const ARRIVAL_GRACE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum SessionStartup {
    #[default]
    Established,
    Starting(Instant),
    Failed,
}

impl SessionStartup {
    pub(crate) const fn starting(now: Instant) -> Self {
        Self::Starting(now)
    }

    /// Observe child liveness/exit using exact `ChildExitObservation` and an
    /// explicit `proven_refusal` predicate (independent proof of resume refusal
    /// with no submission). Never infer resume refusal from exit alone.
    pub(crate) fn observe_with_evidence(
        &mut self,
        observation: ChildExitObservation,
        resumed: Option<&str>,
        proven_refusal: bool,
        now: Instant,
    ) -> Option<ExitedPanel> {
        match (*self, observation) {
            (Self::Starting(started), ChildExitObservation::Running) => {
                if now.saturating_duration_since(started) >= ARRIVAL_GRACE {
                    *self = Self::Established;
                }
                None
            }
            (Self::Starting(_), ChildExitObservation::Exited { success: true }) => {
                *self = Self::Established;
                Some(ExitedPanel::Close)
            }
            (Self::Starting(_), ChildExitObservation::Exited { success: false }) => {
                *self = Self::Failed;
                if proven_refusal
                    && let Some(id) = resumed
                {
                    Some(ExitedPanel::RetryFresh {
                        refused: id.to_owned(),
                    })
                } else {
                    Some(ExitedPanel::StartupFailed)
                }
            }
            (
                Self::Established,
                ChildExitObservation::Exited { .. } | ChildExitObservation::Unknown,
            ) => Some(ExitedPanel::Close),
            (Self::Starting(_), ChildExitObservation::Unknown)
            | (Self::Established, ChildExitObservation::Running)
            | (Self::Failed, _) => None,
        }
    }

    /// Compatibility wrapper used by M1 startup tests prior to Task 14's
    /// explicit refusal-evidence cutover.
    #[cfg(test)]
    pub(crate) fn observe(
        &mut self,
        observation: ChildExitObservation,
        resumed: Option<&str>,
        now: Instant,
    ) -> Option<ExitedPanel> {
        self.observe_with_evidence(observation, resumed, resumed.is_some(), now)
    }
}

#[derive(Debug, Default)]
pub(crate) struct ResumeRefusals {
    startup: SessionStartup,
    resumed: Option<String>,
    submission_sent: bool,
    refused: HashSet<String>,
}

impl ResumeRefusals {
    pub(crate) fn arm(&mut self, session_id: Option<String>, now: Instant) {
        self.resumed = session_id;
        self.submission_sent = false;
        self.startup = SessionStartup::starting(now);
    }

    pub(crate) fn disarm(&mut self) {
        self.resumed = None;
        self.submission_sent = false;
        self.startup = SessionStartup::Established;
    }

    pub(crate) const fn mark_submission_sent(&mut self) {
        self.submission_sent = true;
    }

    pub(crate) fn observe(
        &mut self,
        observation: ChildExitObservation,
        now: Instant,
    ) -> Option<ExitedPanel> {
        let proven = self.resumed.is_some()
            && !self.submission_sent
            && matches!(observation, ChildExitObservation::Exited { success: false });
        self.startup
            .observe_with_evidence(observation, self.resumed.as_deref(), proven, now)
    }

    pub(crate) fn refuse(&mut self, session_id: String) {
        self.refused.insert(session_id);
    }

    #[must_use]
    pub(crate) fn was_refused(&self, session_id: &str) -> bool {
        self.refused.contains(session_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExitedPanel {
    /// An established conversation ended. Additional closes; Main relaunches.
    Close,
    RetryFresh {
        refused: String,
    },
    /// A fresh generation never established. Keep its saved identity unavailable.
    StartupFailed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resumed_agent_that_fails_on_arrival_is_a_refusal_to_retry_fresh() {
        let now = Instant::now();
        let mut startup = SessionStartup::starting(now);
        assert_eq!(
            startup.observe(
                ChildExitObservation::Exited { success: false },
                Some("held-session"),
                now
            ),
            Some(ExitedPanel::RetryFresh {
                refused: "held-session".to_owned()
            })
        );
        assert_eq!(
            startup.observe(
                ChildExitObservation::Exited { success: false },
                Some("held-session"),
                now
            ),
            None
        );
    }

    #[test]
    fn a_clean_early_exit_or_unknown_observation_never_infers_refusal() {
        let now = Instant::now();
        let mut clean = SessionStartup::starting(now);
        assert_eq!(
            clean.observe(
                ChildExitObservation::Exited { success: true },
                Some("clean-session"),
                now
            ),
            Some(ExitedPanel::Close)
        );
        let mut unknown = SessionStartup::starting(now);
        assert_eq!(
            unknown.observe(ChildExitObservation::Unknown, Some("unknown-session"), now),
            None
        );
        // Non-zero early exit without independent refusal proof must NOT infer RetryFresh.
        let mut unproven = SessionStartup::starting(now);
        assert_eq!(
            unproven.observe_with_evidence(
                ChildExitObservation::Exited { success: false },
                Some("unproven-session"),
                false,
                now
            ),
            Some(ExitedPanel::StartupFailed)
        );
        // Independent refusal proof allows RetryFresh.
        let mut proven = SessionStartup::starting(now);
        assert_eq!(
            proven.observe_with_evidence(
                ChildExitObservation::Exited { success: false },
                Some("proven-session"),
                true,
                now
            ),
            Some(ExitedPanel::RetryFresh {
                refused: "proven-session".to_owned()
            })
        );
    }

    #[test]
    fn only_an_observed_healthy_generation_has_a_normal_exit_on_failure() {
        let now = Instant::now();
        for resumed in [None, Some("worked-fine")] {
            let mut startup = SessionStartup::starting(now);
            assert_eq!(
                startup.observe(
                    ChildExitObservation::Running,
                    resumed,
                    now + Duration::from_secs(6)
                ),
                None
            );
            assert_eq!(
                startup.observe(
                    ChildExitObservation::Exited { success: false },
                    resumed,
                    now + Duration::from_secs(7)
                ),
                Some(ExitedPanel::Close)
            );
        }
    }

    #[test]
    fn delayed_observation_does_not_turn_a_failed_startup_into_a_normal_exit() {
        let now = Instant::now();
        let mut startup = SessionStartup::starting(now);
        assert_eq!(
            startup.observe(
                ChildExitObservation::Exited { success: false },
                None,
                now + Duration::from_secs(60)
            ),
            Some(ExitedPanel::StartupFailed)
        );
        assert_eq!(
            startup.observe(
                ChildExitObservation::Exited { success: false },
                None,
                now + Duration::from_secs(120)
            ),
            None
        );
    }

    #[test]
    fn a_briefly_live_generation_is_not_yet_established() {
        let now = Instant::now();
        let mut startup = SessionStartup::starting(now);
        assert_eq!(
            startup.observe(
                ChildExitObservation::Running,
                None,
                now + Duration::from_secs(1)
            ),
            None
        );
        assert_eq!(
            startup.observe(
                ChildExitObservation::Exited { success: false },
                None,
                now + Duration::from_secs(2)
            ),
            Some(ExitedPanel::StartupFailed)
        );
    }

    #[test]
    fn a_refused_id_stays_refused_for_the_rest_of_the_run() {
        let mut refusals = ResumeRefusals::default();
        refusals.refuse("held".to_owned());
        assert!(refusals.was_refused("held"));
        assert!(!refusals.was_refused("some-other-session"));
    }

    #[test]
    fn a_fresh_replacement_receives_its_own_startup_guard() {
        let now = Instant::now();
        let mut refusals = ResumeRefusals::default();
        refusals.arm(Some("refused".to_owned()), now);
        assert!(matches!(
            refusals.observe(ChildExitObservation::Exited { success: false }, now),
            Some(ExitedPanel::RetryFresh { .. })
        ));
        refusals.disarm();
        refusals.arm(None, now);
        assert_eq!(
            refusals.observe(ChildExitObservation::Exited { success: false }, now),
            Some(ExitedPanel::StartupFailed)
        );
        assert_eq!(
            refusals.observe(ChildExitObservation::Exited { success: false }, now),
            None
        );
    }
}
