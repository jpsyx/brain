//! The final prepared-launch handoff must preserve unrelated key processing.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

#[test]
fn final_manual_spawn_does_not_wait_for_an_ownership_writer() {
    for kind in AgentKind::ALL {
        final_spawn(kind, false, false, true);
        final_spawn(kind, false, false, false);
    }
}

#[test]
fn final_manual_spawn_does_not_wait_for_the_maintenance_record_mutex() {
    for kind in AgentKind::ALL {
        final_spawn(kind, true, false, true);
        final_spawn(kind, true, false, false);
    }
}

#[test]
fn canceled_exact_preparation_cannot_spawn_or_block_navigation() {
    for kind in AgentKind::ALL {
        for maintenance in [false, true] {
            final_spawn(kind, maintenance, true, true);
            final_spawn(kind, maintenance, true, false);
        }
    }
}

fn final_spawn(kind: AgentKind, maintenance: bool, canceled: bool, main: bool) {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, kind);
    let recording = TransportRecording::default();
    let settled = prepare(&mut app, main, recording.transport());
    let handle = app.brain.projected_handles()[0];
    let deadline = Instant::now() + Duration::from_secs(10);
    assert!(recording.launch_specs().is_empty());
    let original = owned_launches(&temporary).remove(0).launch_nonce;
    if canceled {
        app.brain.cancel_pending_target(&settled.target);
    }
    let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let maintenance_worker = maintenance.then(|| {
        let mine = mine.clone();
        std::thread::spawn(move || mine.maintain(|_| None))
    });
    if maintenance {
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

    app.dispatch_authorized_pending_launch(settled);
    if !canceled && !maintenance {
        while !mine.record_locked_for_test() {
            assert!(Instant::now() < deadline, "spawn never reached the writer");
            std::thread::yield_now();
        }
    }
    if main && !canceled {
        assert!(app.open_or_focus_brain(Some("queued followup")));
    }
    app.poll_pending_launches();
    app.focus_tasks();
    crate::tui::event_loop::update_application(
        &mut app,
        &crossterm::event::Event::Key(crossterm::event::KeyEvent::new(
            KeyCode::Char('/'),
            crossterm::event::KeyModifiers::NONE,
        )),
    );
    assert!(app.tasks.is_searching());
    let _ = input.send(());
    let responsive = release.join().unwrap();
    if let Some(worker) = maintenance_worker {
        worker.join().unwrap().unwrap();
    }

    if canceled {
        assert!(recording.launch_specs().is_empty());
    } else {
        while app.brain.active_controller(handle.tab).is_none() {
            app.poll_pending_launches();
            assert!(Instant::now() < deadline, "accepted launch did not finish");
            std::thread::yield_now();
        }
        assert_eq!(recording.launch_specs().len(), 1);
        assert_eq!(owned_launches(&temporary)[0].launch_nonce, original);
        assert_eq!(
            app.brain.active_phase(handle.tab),
            Some(AdmissionPhase::Live)
        );
        assert_eq!(app.shell.focus(), Panel::Tasks);
        if main {
            let spec = &recording.launch_specs()[0];
            assert!(
                spec.command.contains("first message"),
                "{kind:?} initial prompt"
            );
            assert!(!spec.command.contains("queued followup"));
            assert!(recording.inputs().is_empty());
        }
        app.close_session_target(CloseTarget::Tab(handle));
    }
    assert!(mine.leave().unwrap().is_empty());
    assert!(owned_launches(&temporary).is_empty());
    assert!(responsive, "{kind:?}: final spawn blocked the next key");
}

use crate::tui::state::{AdmissionPhase, CloseTarget, SettledPendingLaunch};

fn prepare(app: &mut App, main: bool, transport: Box<dyn AgentTransport>) -> SettledPendingLaunch {
    app.brain.use_real_async_workers_for_test();
    if main {
        app.brain.replace_brain_transport(transport);
        assert!(app.open_or_focus_brain(Some("first message")));
    } else {
        app.brain.replace_manual_transport(transport);
        app.start_default_manual_session();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut ready = app.brain.poll_pending_launches();
        if let Some(settled) = ready.pop() {
            assert!(ready.is_empty());
            assert!(settled.outcome.is_ok());
            return settled;
        }
        assert!(Instant::now() < deadline, "preparation did not finish");
        std::thread::yield_now();
    }
}

#[test]
fn close_during_spawn_writer_wait_prevents_entry_and_keeps_the_exact_registration_until_drained() {
    for kind in AgentKind::ALL {
        for main in [true, false] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            let settled = prepare(&mut app, main, recording.transport());
            let handle = app.brain.projected_handles()[0];
            let target = settled.target.clone();
            let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
            writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
            app.dispatch_authorized_pending_launch(settled);
            let deadline = Instant::now() + Duration::from_secs(2);
            while !mine.record_locked_for_test() {
                assert!(
                    Instant::now() < deadline,
                    "spawn did not reach ownership wait"
                );
                std::thread::yield_now();
            }

            app.close_session_target(CloseTarget::Tab(handle));
            let closing = app.brain.active_phase(handle.tab);
            let duplicate = app.brain.preflight_pending_launch(&target);
            let registrations = app
                .services
                .manual_sessions(&app.manual_session_scope())
                .unwrap();
            writer.execute_batch("ROLLBACK").unwrap();
            app.drain_pending_launches_for_test();
            assert!(
                recording.launch_specs().is_empty(),
                "{kind:?} entered transport after cancel"
            );
            assert_eq!(closing, Some(AdmissionPhase::Closing));
            assert!(duplicate.is_err());
            assert_eq!(registrations.len(), 1);
            assert!(app.brain.projected_handles().is_empty());
            assert!(
                app.services
                    .manual_sessions(&app.manual_session_scope())
                    .unwrap()
                    .is_empty()
            );
            assert!(app.status.error().is_none());
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

mod abandonment;
mod adoption;
mod custody;
mod entry;
mod reservation;
