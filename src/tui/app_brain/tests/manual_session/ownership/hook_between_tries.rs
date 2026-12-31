//! Close while the real `SessionStart` hook waits for the machine record.

use std::time::{Duration, Instant};

use super::*;

#[test]
fn closing_main_revokes_between_the_tries_of_a_waiting_start_hook() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());
        assert!(app.open_or_focus_brain(None));
        let spec = recording.launch_specs().remove(0);
        let grant = Path::new(environment_value(&spec, "BRAIN_LIFECYCLE_DIR")).join("grant.json");
        let record = record_writer(&mine);
        let session = uuid::Uuid::new_v4().to_string();
        let mut hook = StartHook::start(&spec, kind, &session);
        hook.wait_for_a_try(app.context.state_db_path());

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut slowest = Duration::ZERO;
        let mut started = Instant::now();
        assert!(!app.close_main_session());
        loop {
            app.poll_pending_launches();
            next_search_key(&mut app);
            slowest = slowest.max(started.elapsed());
            if !grant.exists() {
                break;
            }
            assert!(Instant::now() < deadline, "{kind:?}: never revoked");
            std::thread::sleep(Duration::from_millis(5));
            started = Instant::now();
        }
        assert!(hook.is_running(), "{kind:?}: revoked after the hook ended");
        assert!(slowest < Duration::from_secs(1), "{kind:?}: {slowest:?}");
        assert!(app.brain.has_retained_cleanups());
        assert_eq!(recording.shutdowns(), 0, "{kind:?}: stopped unrecorded");

        drop(record);
        hook.finish();
        while app.brain.has_retained_cleanups() {
            app.poll_pending_launches();
            assert!(Instant::now() < deadline + Duration::from_secs(10));
            std::thread::yield_now();
        }
        assert_eq!(recording.shutdowns(), 1, "{kind:?}");
        let bound: u32 = rusqlite::Connection::open(app.context.state_db_path())
            .unwrap()
            .query_row(
                "SELECT count(*) FROM brain_sessions WHERE agent_session_id = ?1",
                [&session],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(bound, 0, "{kind:?}: a revoked hook bound its session");
        assert!(app.shutdown_agent_controllers().is_empty());
        assert!(mine.leave().unwrap().is_empty());
    }
}
