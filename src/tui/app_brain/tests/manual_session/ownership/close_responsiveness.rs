use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

#[test]
fn closing_manual_sessions_keeps_input_responsive_while_the_record_writer_is_busy() {
    responsive_close(
        Contention::RecordWriter,
        &[SessionRole::Main, SessionRole::Additional],
        false,
    );
}

#[test]
fn closing_manual_sessions_keeps_input_responsive_while_maintenance_holds_the_record() {
    responsive_close(
        Contention::Maintenance,
        &[SessionRole::Main, SessionRole::Additional],
        false,
    );
}

#[test]
fn skill_close_retains_custody_without_blocking_input_under_record_contention() {
    for contention in [Contention::RecordWriter, Contention::Maintenance] {
        responsive_close(contention, &[SessionRole::Skill], false);
    }
}

#[test]
fn every_close_keeps_input_responsive_while_a_hook_holds_the_grant_lock() {
    for contention in [Contention::FirstRevocation, Contention::SecondRevocation] {
        responsive_close(
            contention,
            &[
                SessionRole::Main,
                SessionRole::Additional,
                SessionRole::Skill,
            ],
            false,
        );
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
    for contention in [
        Contention::RecordWriter,
        Contention::Maintenance,
        Contention::FirstRevocation,
        Contention::SecondRevocation,
    ] {
        responsive_close(
            contention,
            &[SessionRole::Main, SessionRole::Additional],
            true,
        );
    }
}

/// What someone else holds while an agent is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Contention {
    RecordWriter,
    Maintenance,
    /// The grant's lock, before the agent is stopped.
    FirstRevocation,
    /// The grant's lock, taken while the agent stops.
    SecondRevocation,
}

fn responsive_close(contention: Contention, roles: &[SessionRole], bulk: bool) {
    for kind in AgentKind::ALL {
        for &role in roles {
            let main = role == SessionRole::Main;
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            let first_stop = FirstStop::default();
            let transport = first_stop.transport(recording.transport());
            let tab = if main {
                app.brain.replace_brain_transport(transport);
                assert!(app.open_or_focus_brain(None));
                BrainTab::Main
            } else if role == SessionRole::Skill {
                app.brain
                    .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
                app.brain.replace_session_transport(transport);
                app.open_triage_tab();
                app.effective_brain_tab().unwrap()
            } else {
                app.brain.replace_manual_transport(transport);
                app.start_manual_session(name("Taxes"));
                BrainTab::Session(active_additional(&app))
            };
            let original = owned_launches(&temporary).remove(0);
            let held = HeldLock::default();
            let grant = grant_lock(&app, &recording.launch_specs()[0], role);
            match contention {
                Contention::FirstRevocation => held.hold(grant()),
                Contention::SecondRevocation => {
                    let held = held.clone();
                    first_stop.run(move || held.hold(grant()));
                }
                Contention::RecordWriter | Contention::Maintenance => {
                    held.hold(record_writer(&mine));
                }
            }
            let maintenance = contention == Contention::Maintenance;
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

            let retained = held.while_held(&mut app, |app| {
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
                app.brain.has_retained_cleanups()
            });
            if let Some(drain) = drain {
                drain.join().unwrap().unwrap();
            }
            assert!(
                retained,
                "{contention:?} {kind:?}, role={role:?}: close lost cleanup custody"
            );
            assert_eq!(
                recording.shutdowns(),
                usize::from(contention == Contention::SecondRevocation),
                "{contention:?} {kind:?}, role={role:?}"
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
            assert_eq!(
                recording.shutdowns(),
                1,
                "{contention:?} {kind:?}, role={role:?}: not exactly one stop"
            );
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
