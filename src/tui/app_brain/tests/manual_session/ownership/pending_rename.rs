use std::time::{Duration, Instant};

use super::*;
use crate::tui::app_manual_session::ManualLaunchTarget;

#[test]
fn canceling_renamed_resumed_preparation_releases_the_unstarted_conversation() {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_manual_transport(TransportRecording::default().transport());
    app.start_manual_session(name("Taxes"));
    let tab = active_additional(&app);
    let record = app
        .services
        .manual_sessions(&interactive_scope(&app))
        .unwrap()
        .remove(0);
    let native = record.agent_session.as_str().to_owned();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &native);
    app.brain
        .active_controller_mut(BrainTab::Session(tab))
        .unwrap()
        .shutdown()
        .unwrap();
    assert!(owned_launches(&temporary).is_empty());
    app.brain.use_real_async_workers_for_test();
    let recording = TransportRecording::default();
    app.brain.replace_manual_transport(recording.transport());
    app.launch_manual_session(
        ManualLaunchTarget::Additional {
            record,
            tab_id: Some(tab),
        },
        None,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let rows = owned_launches(&temporary);
        if rows.len() == 1 && rows[0].state == LaunchState::Claimed {
            assert_eq!(rows[0].native_id.as_deref(), Some(native.as_str()));
            break;
        }
        assert!(Instant::now() < deadline, "preparation did not claim");
        std::thread::yield_now();
    }
    assert!(recording.launch_specs().is_empty());

    app.rename_manual_session(tab, &name("Accounts")).unwrap();
    assert_eq!(app.active_brain_tab_title(), Some("Accounts"));
    app.close_manual_session(tab);
    while app.brain.retired_pending_worker_count() > 0 {
        app.brain.drain_retired_pending_workers();
        assert!(Instant::now() < deadline, "canceled worker did not stop");
        std::thread::yield_now();
    }

    assert!(recording.launch_specs().is_empty());
    assert!(
        mine.leave().unwrap().is_empty(),
        "a canceled never-spawned conversation must not remain owned"
    );
    assert!(owned_launches(&temporary).is_empty());
}

#[test]
fn accepted_resumed_launch_publishes_the_latest_pending_title_for_every_frontend() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir_in("/tmp").unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.brain
            .replace_manual_transport(TransportRecording::default().transport());
        app.start_manual_session(name("Taxes"));
        let tab = active_additional(&app);
        let record = app
            .services
            .manual_sessions(&interactive_scope(&app))
            .unwrap()
            .remove(0);
        let native = record.agent_session.as_str().to_owned();
        let _claude = (kind == AgentKind::Claude)
            .then(|| ClaudeTranscript::create(app.context.workspace().root(), &native));
        let sessions = temporary.path().join("codex-sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join(format!("rollout-2026-12-29T00-00-00-{native}.jsonl")),
            "{}\n",
        )
        .unwrap();
        let _codex = (kind == AgentKind::Codex)
            .then(|| crate::agent::override_codex_sessions_dir_for_test(&sessions));
        let _pi = (kind == AgentKind::Pi).then(|| PiSession::create(&temporary, &native));
        app.brain
            .active_controller_mut(BrainTab::Session(tab))
            .unwrap()
            .shutdown()
            .unwrap();
        app.services
            .release_manual_session(&record.id, &interactive_scope(&app))
            .unwrap();
        app.brain.use_real_async_workers_for_test();
        let recording = TransportRecording::default();
        app.brain.replace_manual_transport(recording.transport());
        app.launch_manual_session(
            ManualLaunchTarget::Additional {
                record,
                tab_id: Some(tab),
            },
            None,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while owned_launches(&temporary).is_empty() {
            assert!(Instant::now() < deadline, "preparation did not claim");
            std::thread::yield_now();
        }
        assert_eq!(owned_launches(&temporary)[0].state, LaunchState::Claimed);
        assert!(recording.launch_specs().is_empty());
        app.rename_manual_session(tab, &name("Accounts")).unwrap();
        app.rename_manual_session(tab, &name("Ledger")).unwrap();

        let logs = crate::logging::capture_logs(|| {
            while app.brain.has_pending_launches() {
                app.poll_pending_launches();
                assert!(Instant::now() < deadline, "launch did not finish");
                std::thread::yield_now();
            }
        });

        assert_eq!(
            recording.launch_specs().len(),
            1,
            "{kind:?}: {:?}; {logs:?}",
            app.status.error()
        );
        mine.maintain(|_| None).unwrap();
        let rows = owned_launches(&temporary);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].native_id.as_deref(), Some(native.as_str()));
        assert_eq!(rows[0].tab_title, "Ledger", "{kind:?}");
        assert_eq!(app.active_brain_tab_title(), Some("Ledger"));
        let saved = app
            .services
            .manual_sessions(&interactive_scope(&app))
            .unwrap()
            .remove(0);
        assert_eq!(saved.name.as_str(), "Ledger");
        assert_eq!(saved.agent_session.as_str(), native);
        app.close_manual_session(tab);
        assert!(mine.leave().unwrap().is_empty());
    }
}
