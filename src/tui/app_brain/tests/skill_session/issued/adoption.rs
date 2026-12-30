use super::*;
use crate::tui::state::AdmissionKind;

#[test]
fn legitimate_early_completion_survives_adoption_and_closes_only_its_original_tab() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let probe = CompletionSignalLaunchProbe::new(&app);
        let settled = prepare(&mut app, probe.transport());
        let token = token(&settled);
        let target = settled.target.clone();
        let handle = app.brain.projected_handles()[0];
        app.dispatch_authorized_pending_launch(settled);
        wait_until_unread(&app, &target);
        assert_eq!(probe.token_opt().as_deref(), Some(token.as_str()));
        assert!(
            crate::skill_session::signal::read_signal(app.context.workspace(), &token).is_some()
        );
        assert_eq!(
            app.brain.active_phase(handle.tab),
            Some(AdmissionPhase::Starting)
        );
        app.tick_skill_sessions();
        assert_eq!(probe.shutdowns(), 0);
        app.poll_pending_launches();
        assert_eq!(
            app.brain.active_phase(handle.tab),
            Some(AdmissionPhase::Live)
        );
        assert_eq!(
            app.brain
                .skill_session_token(SkillSessionKey::DailyTriage)
                .as_deref(),
            Some(token.as_str())
        );
        assert!(
            app.brain
                .take_pending_skill_token(SkillSessionKey::DailyTriage)
                .is_none()
        );
        app.tick_skill_sessions();
        app.tick_skill_sessions();
        assert_eq!(probe.shutdowns(), 1);
        assert!(app.brain.projected_handles().is_empty());
        assert_retired(&app, &token);
        assert!(mine.leave().unwrap().is_empty());
    }
}

#[test]
fn missing_or_replaced_admission_never_allocates_a_fallback_tab_or_clears_the_new_signal() {
    for kind in AgentKind::ALL {
        for issued in [false, true] {
            for replace in [false, true] {
                let temporary = tempfile::tempdir().unwrap();
                let (mut app, mine) = test_app_with_ownership(&temporary, kind);
                let recording = TransportRecording::default();
                let settled = prepare(&mut app, recording.transport());
                let original_token = token(&settled);
                let target = settled.target.clone();
                let original = app.brain.projected_handles()[0];
                let mut prepared = Some(settled);
                if issued {
                    app.dispatch_authorized_pending_launch(prepared.take().unwrap());
                    wait_until_unread(&app, &target);
                }
                app.brain.admissions_mut().remove(original);
                let replacement = replace.then(|| {
                    app.brain
                        .admissions_mut()
                        .admit_session(
                            AdmissionKind::Skill(SkillSessionKey::DailyTriage),
                            "Replacement",
                        )
                        .unwrap()
                });
                if let Some(handle) = replacement {
                    crate::skill_session::signal::register_slot(
                        app.context.workspace(),
                        "replacement",
                        handle.generation,
                        &app.context.server_local_capability_id(),
                    )
                    .unwrap();
                    app.brain.record_pending_skill_token(
                        SkillSessionKey::DailyTriage,
                        "replacement".into(),
                    );
                    crate::skill_session::signal::record_done(
                        app.context.workspace(),
                        "replacement",
                        &[],
                    )
                    .unwrap();
                }
                if let Some(prepared) = prepared {
                    app.dispatch_authorized_pending_launch(prepared);
                }
                app.poll_pending_launches();
                assert_eq!(recording.launch_specs().len(), usize::from(issued));
                assert_eq!(
                    app.brain.projected_handles(),
                    replacement.into_iter().collect::<Vec<_>>()
                );
                assert!(app.brain.active_controller(original.tab).is_none());
                assert_retired(&app, &original_token);
                if replace {
                    assert_eq!(
                        app.brain
                            .take_pending_skill_token(SkillSessionKey::DailyTriage)
                            .as_deref(),
                        Some("replacement")
                    );
                    assert!(
                        crate::skill_session::signal::read_signal(
                            app.context.workspace(),
                            "replacement"
                        )
                        .is_some()
                    );
                    crate::skill_session::signal::clear(app.context.workspace(), "replacement");
                }
                assert!(mine.leave().unwrap().is_empty());
            }
        }
    }
}

#[test]
fn a_changed_phase_key_or_generation_rejects_an_unread_controller_on_the_same_tab() {
    for kind in AgentKind::ALL {
        for (key, phase, newer) in [
            (SkillSessionKey::DailyTriage, AdmissionPhase::Live, false),
            (SkillSessionKey::Custom(0), AdmissionPhase::Starting, false),
            (SkillSessionKey::DailyTriage, AdmissionPhase::Starting, true),
        ] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            let settled = prepare(&mut app, recording.transport());
            let target = settled.target.clone();
            let original = app.brain.projected_handles()[0];
            let BrainTab::Session(id) = original.tab else {
                panic!("expected a Skill tab")
            };
            app.dispatch_authorized_pending_launch(settled);
            wait_until_unread(&app, &target);

            let admissions = app.brain.admissions_mut();
            let current = if phase == AdmissionPhase::Live {
                admissions.mark_live(original).unwrap();
                original
            } else {
                admissions.remove(original);
                admissions.set_next_tab_id_for_test(id.0);
                if !newer {
                    admissions.set_next_generation_for_test(original.generation);
                }
                admissions
                    .admit_session(AdmissionKind::Skill(key), "Current")
                    .unwrap()
            };
            app.poll_pending_launches();
            assert_eq!(recording.shutdowns(), 1);
            assert!(app.brain.active_controller(original.tab).is_none());
            assert_eq!(app.brain.projected_handles(), [current]);
            assert_eq!(app.brain.active_phase(original.tab), Some(phase));
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

#[test]
fn stale_token_for_the_same_starting_handle_cannot_remove_a_new_signal_admission() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Pi);
    let recording = TransportRecording::default();
    let settled = prepare(&mut app, recording.transport());
    let target = settled.target.clone();
    let handle = app.brain.projected_handles()[0];
    app.dispatch_authorized_pending_launch(settled);
    wait_until_unread(&app, &target);
    app.brain
        .record_pending_skill_token(SkillSessionKey::DailyTriage, "replacement".into());
    app.poll_pending_launches();
    assert_eq!(recording.shutdowns(), 1);
    assert_eq!(
        app.brain
            .take_pending_skill_token(SkillSessionKey::DailyTriage)
            .as_deref(),
        Some("replacement")
    );
    assert_eq!(app.brain.projected_handles(), [handle]);
    assert!(mine.leave().unwrap().is_empty());
}

#[test]
fn ordered_quit_of_a_stale_worker_preserves_a_replacement_signal_through_stop_retry() {
    use crate::skill_session::signal;

    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let recording = TransportRecording::default();
        recording.fail_next_shutdown("quit still live");
        let settled = prepare(&mut app, recording.transport());
        let original = token(&settled);
        let target = settled.target.clone();
        let handle = app.brain.projected_handles()[0];
        app.dispatch_authorized_pending_launch(settled);
        wait_until_unread(&app, &target);
        signal::register_slot(
            app.context.workspace(),
            "replacement",
            handle.generation,
            &app.context.server_local_capability_id(),
        )
        .unwrap();
        app.brain
            .record_pending_skill_token(SkillSessionKey::DailyTriage, "replacement".into());
        signal::record_done(app.context.workspace(), "replacement", &[]).unwrap();

        assert_eq!(app.shutdown_agent_controllers().len(), 1);
        assert!(app.brain.has_retained_failed(&target));
        assert_retired(&app, &original);
        assert!(app.shutdown_agent_controllers().is_empty());
        assert!(!app.brain.has_retained_cleanups());
        assert_eq!(recording.shutdowns(), 2);
        assert!(mine.leave().unwrap().is_empty());
        assert_eq!(app.brain.projected_handles(), [handle]);
        assert_eq!(
            app.brain
                .take_pending_skill_token(SkillSessionKey::DailyTriage)
                .as_deref(),
            Some("replacement")
        );
        assert!(signal::read_signal(app.context.workspace(), "replacement").is_some());
        signal::clear(app.context.workspace(), "replacement");
    }
}
