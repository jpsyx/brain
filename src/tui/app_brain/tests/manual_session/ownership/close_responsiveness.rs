use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

#[test]
fn closing_manual_sessions_keeps_input_responsive_while_the_record_writer_is_busy() {
    responsive_close(false, &[SessionRole::Main, SessionRole::Additional], false);
}

#[test]
fn closing_manual_sessions_keeps_input_responsive_while_maintenance_holds_the_record() {
    responsive_close(true, &[SessionRole::Main, SessionRole::Additional], false);
}

#[test]
fn skill_close_retains_custody_without_blocking_input_under_record_contention() {
    for maintenance in [false, true] {
        responsive_close(maintenance, &[SessionRole::Skill], false);
    }
}

#[test]
fn ordered_quit_waits_for_a_retained_interactive_close_before_releasing_custody() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.brain
        .replace_brain_transport(TransportRecording::default().transport());
    assert!(app.open_or_focus_brain(None));
    let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    assert!(!app.close_main_session());
    assert!(app.brain.has_retained_cleanups());
    let (done, finished) = mpsc::channel();
    let release = std::thread::spawn(move || {
        let waited = finished.recv_timeout(Duration::from_millis(250)).is_err();
        writer.execute_batch("ROLLBACK").unwrap();
        waited
    });

    let errors = app.shutdown_agent_controllers();
    let _ = done.send(());

    assert!(
        release.join().unwrap(),
        "ordered quit returned before retained cleanup settled"
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert!(!app.brain.has_retained_cleanups());
    assert_eq!(owned_launches(&temporary)[0].state, LaunchState::Reserved);
    assert!(mine.leave().unwrap().is_empty());
}

#[test]
fn bulk_manual_close_and_repeat_keep_input_responsive_without_a_false_failure() {
    for maintenance in [false, true] {
        responsive_close(
            maintenance,
            &[SessionRole::Main, SessionRole::Additional],
            true,
        );
    }
}

fn responsive_close(maintenance: bool, roles: &[SessionRole], bulk: bool) {
    for kind in AgentKind::ALL {
        for &role in roles {
            let main = role == SessionRole::Main;
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            let tab = if main {
                app.brain.replace_brain_transport(recording.transport());
                assert!(app.open_or_focus_brain(None));
                BrainTab::Main
            } else if role == SessionRole::Skill {
                app.brain
                    .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
                app.brain.replace_session_transport(recording.transport());
                app.open_triage_tab();
                app.effective_brain_tab().unwrap()
            } else {
                app.brain.replace_manual_transport(recording.transport());
                app.start_manual_session(name("Taxes"));
                BrainTab::Session(active_additional(&app))
            };
            let original = owned_launches(&temporary).remove(0);
            let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
            writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
            let drain = maintenance.then(|| {
                let mine = mine.clone();
                std::thread::spawn(move || mine.maintain(|_| None))
            });
            if maintenance {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !mine.record_locked_for_test() {
                    assert!(
                        Instant::now() < deadline,
                        "maintenance did not take the record"
                    );
                    std::thread::yield_now();
                }
            }
            let (input, handled) = mpsc::channel();
            let release = std::thread::spawn(move || {
                let responsive = handled.recv_timeout(Duration::from_secs(1)).is_ok();
                writer.execute_batch("ROLLBACK").unwrap();
                responsive
            });

            if bulk {
                app.preserve_all_manual_sessions();
                app.preserve_all_manual_sessions();
            } else {
                match tab {
                    BrainTab::Main => {
                        app.close_main_session();
                    }
                    BrainTab::Session(id) if role == SessionRole::Skill => {
                        app.close_skill_session(id);
                    }
                    BrainTab::Session(id) => app.close_manual_session(id),
                }
            }
            app.poll_pending_launches();
            let retained = app.brain.has_retained_cleanups();
            app.focus_tasks();
            crate::tui::event_loop::update_application(
                &mut app,
                &Event::Key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE)),
            );
            assert!(app.tasks.is_searching());
            let _ = input.send(());

            let responsive = release.join().unwrap();
            if let Some(drain) = drain {
                drain.join().unwrap().unwrap();
            }
            assert!(
                responsive,
                "{kind:?}, role={role:?}: close blocked the next key"
            );
            assert!(
                retained,
                "{kind:?}, role={role:?}: close lost cleanup custody"
            );
            assert!(
                app.status.error().is_none(),
                "{kind:?}, role={role:?}, bulk={bulk}: contention was reported as a failed close: {:?}",
                app.status.error()
            );
            assert_eq!(
                owned_launches(&temporary)[0].launch_nonce,
                original.launch_nonce
            );
            let deadline = Instant::now() + Duration::from_secs(10);
            while app.brain.has_retained_cleanups() {
                app.poll_pending_launches();
                assert!(
                    Instant::now() < deadline,
                    "normal close did not settle automatically"
                );
                std::thread::yield_now();
            }
            if main {
                let rows = owned_launches(&temporary);
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].launch_nonce, original.launch_nonce);
                assert_eq!(rows[0].state, LaunchState::Reserved);
            } else {
                assert!(owned_launches(&temporary).is_empty());
            }
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}
