//! A launched agent can be left without a tab ID to live in.

use super::super::restoration::saved_record;
use super::*;

#[test]
fn an_agent_without_a_tab_is_stopped_without_waiting_for_its_grant_lock() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());
        assert!(app.open_or_focus_brain(None));
        // A contended close hands back the launched controller, still running.
        let record = record_writer(&mine);
        assert!(!app.close_main_session());
        drop(record);
        let launched = app.brain.take_retained_failed_controllers().remove(0);
        crate::tui::state::exhaust_session_tab_ids(&mut app.brain);
        let held = HeldLock::default();
        held.hold(workspace_writer(app.context.state_db_path()));

        held.while_held(&mut app, |app| {
            app.brain
                .add_manual_session_at(
                    saved_record("saved-taxes", "conversation", "Taxes", 1),
                    launched.controller,
                    None,
                    std::time::Instant::now(),
                )
                .unwrap_err();
            assert!(app.brain.has_retained_cleanups(), "{kind:?}");
        });

        assert_eq!(recording.shutdowns(), 0, "{kind:?}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.brain.has_retained_cleanups() {
            app.poll_pending_launches();
            assert!(std::time::Instant::now() < deadline, "{kind:?}");
        }
        assert_eq!(recording.shutdowns(), 1, "{kind:?}");
        // The stopped launch was Main's, whose conversation stays reserved.
        let rows = owned_launches(&temporary);
        assert_eq!(rows.len(), 1, "{kind:?}");
        assert_eq!(rows[0].state, LaunchState::Reserved, "{kind:?}");
        assert!(mine.leave().unwrap().is_empty());
    }
}
