//! Skill workers keep the original admission and signal until adoption or stop.

use crate::agent::{AgentController, AgentError, IssuedSpawn};
use crate::skill_session::{SkillSessionKey, SkillSessionSpec};
use crate::tui::App;
use crate::tui::model::{BrainTab, SessionHandle};
use crate::tui::state::{
    AdmissionKind, AdmissionPhase, PendingLaunchTarget, RetainedFailedController,
    SettledSkillLaunch,
};

pub(crate) struct SkillCleanup {
    pub(crate) key: SkillSessionKey,
    pub(crate) generation: u64,
    pub(crate) handle: SessionHandle,
    pub(crate) token: String,
}

struct SkillHandoff {
    cleanup: SkillCleanup,
    spec: SkillSessionSpec,
    focus: bool,
}

pub(in crate::tui) struct SkillSpawn {
    pub(in crate::tui) target: PendingLaunchTarget,
    spawn: IssuedSpawn,
    handoff: SkillHandoff,
}

impl SkillSpawn {
    pub(in crate::tui) fn cancel(&self) {
        self.spawn.cancel();
    }

    pub(in crate::tui) fn is_finished(&self) -> bool {
        self.spawn.is_finished()
    }

    pub(in crate::tui) const fn handle(&self) -> SessionHandle {
        self.handoff.cleanup.handle
    }

    pub(in crate::tui) fn token(&self) -> &str {
        &self.handoff.cleanup.token
    }

    pub(in crate::tui) fn join(self, app: &mut App) -> ReadySkillSpawn<'_> {
        let (controller, result) = self.spawn.finish();
        ReadySkillSpawn {
            app,
            error: result.err(),
            pending: Some((controller, self.handoff)),
        }
    }
}

pub(in crate::tui) struct ReadySkillSpawn<'a> {
    app: &'a mut App,
    error: Option<AgentError>,
    pending: Option<(AgentController, SkillHandoff)>,
}

impl ReadySkillSpawn<'_> {
    fn settle(mut self) {
        let (_, handoff) = self.pending.as_ref().expect("one pending skill handoff");
        if !self.app.skill_destination_matches(&handoff.cleanup) {
            return;
        }
        if let Some(error) = self.error.take() {
            self.app
                .handle_failed_skill_launch(&handoff.spec, &handoff.cleanup.token, error);
            return;
        }
        let opened = format!(
            "skill session opened title={} agent={}",
            handoff.spec.title,
            self.app.context.agent_kind().label()
        );
        let (controller, handoff) = self.pending.take().expect("authorized skill handoff");
        let SkillHandoff {
            cleanup,
            spec,
            focus,
        } = handoff;
        self.app.brain.forget_pending_skill_token(&cleanup);
        self.app.attach_skill_controller(
            cleanup.handle,
            spec.key,
            spec.title,
            cleanup.token,
            controller,
            focus,
        );
        self.app
            .brain
            .failed_sessions_mut()
            .clear_target(&crate::tui::state::FailedSessionTarget::Skill(spec.key));
        self.app.status.clear_alert();
        crate::logging::log(opened);
    }
}

impl Drop for ReadySkillSpawn<'_> {
    fn drop(&mut self) {
        let Some((mut controller, handoff)) = self.pending.take() else {
            return;
        };
        if self.app.skill_destination_matches(&handoff.cleanup) {
            let _ = self
                .app
                .brain
                .admissions_mut()
                .mark_closing(handoff.cleanup.handle);
        }
        controller.reject_unadopted_spawn();
        self.app.retire_skill_signal(&handoff.cleanup.token);
        self.app
            .brain
            .retain_failed_controller(RetainedFailedController {
                target: PendingLaunchTarget::Skill(handoff.cleanup.key),
                controller,
                manual_cleanup: None,
                skill_cleanup: Some(handoff.cleanup),
            });
    }
}

impl App {
    pub(in crate::tui) fn issue_skill_spawn(
        &mut self,
        settled: SettledSkillLaunch,
        generation: u64,
    ) {
        let SettledSkillLaunch {
            handle,
            spec,
            token,
            focus,
            controller,
            prepared,
        } = settled;
        let cleanup = SkillCleanup {
            key: spec.key,
            generation,
            handle,
            token,
        };
        if !self.skill_destination_matches(&cleanup) {
            self.finish_skill_spawn_cleanup(&cleanup);
            return;
        }
        let (spawn, _binding) = controller.issue_spawn(prepared);
        self.brain.retain_skill_spawn(SkillSpawn {
            target: PendingLaunchTarget::Skill(spec.key),
            spawn,
            handoff: SkillHandoff {
                cleanup,
                spec,
                focus,
            },
        });
    }

    pub(in crate::tui) fn collect_skill_spawns(&mut self, quitting: bool) {
        while let Some(ready) = self.next_skill_spawn(quitting) {
            ready.settle();
        }
    }

    fn skill_destination_matches(&self, cleanup: &SkillCleanup) -> bool {
        let target = PendingLaunchTarget::Skill(cleanup.key);
        cleanup.handle.generation == cleanup.generation
            && matches!(cleanup.handle.tab, BrainTab::Session(_))
            && self
                .brain
                .is_pending_generation_authorized(&target, cleanup.generation)
            && self.brain.pending_skill_token_matches(cleanup)
            && self.brain.active_controller(cleanup.handle.tab).is_none()
            && self
                .brain
                .admissions()
                .find_by_tab(cleanup.handle.tab)
                .is_some_and(|entry| {
                    entry.handle == cleanup.handle
                        && entry.kind == AdmissionKind::Skill(cleanup.key)
                        && entry.phase == AdmissionPhase::Starting
                })
    }

    pub(in crate::tui) fn finish_skill_spawn_cleanup(&mut self, cleanup: &SkillCleanup) {
        self.retire_skill_signal(&cleanup.token);
        self.brain.forget_pending_skill_token(cleanup);
        if !self.brain.skill_cleanup_admission_matches(cleanup) {
            return;
        }
        let target = PendingLaunchTarget::Skill(cleanup.key);
        self.brain.admissions_mut().mark_stopped(cleanup.handle);
        self.rollback_failed_launch_admission(&target);
    }
}
