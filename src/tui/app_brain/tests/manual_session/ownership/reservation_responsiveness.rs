use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

#[test]
fn the_reserved_launch_target_survives_shutdown_and_workspace_finalization_retries() {
    for kind in AgentKind::ALL {
        for store_failure in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            app.brain.replace_brain_transport(recording.transport());
            assert!(app.open_or_focus_brain(None));
            let original = owned_launches(&temporary).remove(0).launch_nonce;
            let conn = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
            if store_failure {
                conn.execute_batch("ALTER TABLE manual_sessions RENAME TO saved_manual_sessions")
                    .unwrap();
            } else {
                recording.fail_next_shutdown("fixture shutdown pending");
            }
            assert!(!app.close_main_session());
            if store_failure {
                conn.execute_batch("ALTER TABLE saved_manual_sessions RENAME TO manual_sessions")
                    .unwrap();
            }
            app.poll_pending_launches();
            assert!(!app.brain.has_retained_cleanups());
            let mut identity = crate::ownership::test_support::identity(
                "newer-main",
                "another-conversation",
                SessionRole::Main,
            );
            identity.frontend = kind;
            let mut newer = mine.claim(identity).unwrap();
            newer.mark_spawning().unwrap();
            newer.confirm_exit().unwrap();

            app.release_reserved_main_claim();
            mine.maintain(|_| None).unwrap();

            let rows = owned_launches(&temporary);
            assert!(
                !rows.iter().any(|row| row.launch_nonce == original),
                "{kind:?}, store={store_failure}"
            );
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].launch_nonce, "newer-main");
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

#[test]
fn releasing_the_saved_main_reservation_does_not_release_a_newer_reservation() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.brain
            .replace_brain_transport(TransportRecording::default().transport());
        assert!(app.open_or_focus_brain(None));
        assert!(app.close_main_session());
        let old = owned_launches(&temporary).remove(0);
        let mut identity = crate::ownership::test_support::identity(
            "newer-main",
            "another-conversation",
            SessionRole::Main,
        );
        identity.frontend = kind;
        let mut newer = mine.claim(identity).unwrap();
        newer.mark_spawning().unwrap();
        newer.confirm_exit().unwrap();

        app.release_reserved_main_claim();

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.tick_ownership();
            let rows = owned_launches(&temporary);
            assert!(
                rows.iter().any(|row| row.launch_nonce == "newer-main"),
                "{kind:?}: released a reservation outside the triggering history"
            );
            if !rows.iter().any(|row| row.launch_nonce == old.launch_nonce) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "original reservation was not released"
            );
            std::thread::yield_now();
        }
        assert!(mine.leave().unwrap().is_empty());
    }
}

#[test]
fn releasing_the_saved_main_reservation_does_not_wait_for_an_ownership_writer() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.brain
            .replace_brain_transport(TransportRecording::default().transport());
        assert!(app.open_or_focus_brain(None));
        assert!(app.close_main_session());
        let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let (input, handled) = mpsc::channel();
        let release = std::thread::spawn(move || {
            let responsive = handled.recv_timeout(Duration::from_secs(1)).is_ok();
            writer.execute_batch("ROLLBACK").unwrap();
            responsive
        });

        app.release_reserved_main_claim();
        app.focus_tasks();
        crate::tui::event_loop::update_application(
            &mut app,
            &Event::Key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE)),
        );
        assert!(app.tasks.is_searching());
        let _ = input.send(());

        assert!(
            release.join().unwrap(),
            "{kind:?}: reservation release blocked the next key"
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while !owned_launches(&temporary).is_empty() {
            app.tick_ownership();
            assert!(Instant::now() < deadline, "reservation was not released");
            std::thread::yield_now();
        }
        assert!(mine.leave().unwrap().is_empty());
    }
}
