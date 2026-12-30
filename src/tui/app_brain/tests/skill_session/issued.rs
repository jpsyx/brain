//! Final Skill spawn must leave the actual next input event responsive.

use super::*;
use crate::tui::state::{AdmissionPhase, CloseTarget, PendingLaunchTarget, SettledPendingLaunch};
use std::sync::mpsc;
use std::time::{Duration, Instant};

mod adoption;
mod cancellation;
mod custody;

fn assert_retired(app: &App, token: &str) {
    assert_eq!(
        crate::skill_session::signal::record_done_authorized(
            app.context.workspace(),
            token,
            None,
            &[],
        )
        .unwrap(),
        crate::skill_session::signal::PublishOutcome::Ignored
    );
    assert!(crate::skill_session::signal::read_signal(app.context.workspace(), token).is_none());
}

fn token(settled: &SettledPendingLaunch) -> String {
    let Ok(crate::tui::state::PendingLaunchOutcome::Skill(skill)) = &settled.outcome else {
        panic!("prepared skill")
    };
    skill.token.clone()
}

fn wait_until_unread(app: &App, target: &PendingLaunchTarget) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.brain.issued_worker_finished_for_test(target) {
        assert!(Instant::now() < deadline, "spawn did not finish");
        std::thread::yield_now();
    }
}

fn bundle(app: &App) -> std::path::PathBuf {
    std::fs::read_dir(app.context.workspace().paths().launches_dir())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

fn prepare(app: &mut App, transport: Box<dyn AgentTransport>) -> SettledPendingLaunch {
    app.brain.use_real_async_workers_for_test();
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain.replace_session_transport(transport);
    app.open_triage_tab();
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

fn search(app: &mut App) {
    app.focus_tasks();
    crate::tui::event_loop::update_application(
        app,
        &crossterm::event::Event::Key(crossterm::event::KeyEvent::new(
            KeyCode::Char('/'),
            crossterm::event::KeyModifiers::NONE,
        )),
    );
    assert!(app.tasks.is_searching());
}

#[test]
fn final_skill_spawn_does_not_wait_for_an_ownership_writer() {
    for kind in AgentKind::ALL {
        held_ownership(kind, false);
    }
}

#[test]
fn final_skill_spawn_does_not_wait_for_the_maintenance_record_mutex() {
    for kind in AgentKind::ALL {
        held_ownership(kind, true);
    }
}

fn held_ownership(kind: AgentKind, maintenance: bool) {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, kind);
    let recording = TransportRecording::default();
    let settled = prepare(&mut app, recording.transport());
    let handle = app.brain.projected_handles()[0];
    let nonce = owned_launches(&temporary)[0].launch_nonce.clone();
    let deadline = Instant::now() + Duration::from_secs(10);
    let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let worker = maintenance.then(|| {
        let mine = mine.clone();
        std::thread::spawn(move || mine.maintain(|_| None))
    });
    if maintenance {
        while !mine.record_locked_for_test() {
            assert!(Instant::now() < deadline, "maintenance did not enter");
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
    if !maintenance {
        while !mine.record_locked_for_test() && recording.launch_specs().is_empty() {
            assert!(Instant::now() < deadline, "spawn did not reach writer");
            std::thread::yield_now();
        }
    }
    app.poll_pending_launches();
    search(&mut app);
    let _ = input.send(());
    let responsive = release.join().unwrap();
    if let Some(worker) = worker {
        worker.join().unwrap().unwrap();
    }
    app.drain_pending_launches_for_test();
    assert_eq!(recording.launch_specs().len(), 1);
    assert_eq!(owned_launches(&temporary)[0].launch_nonce, nonce);
    assert_eq!(
        app.brain.active_phase(handle.tab),
        Some(AdmissionPhase::Live)
    );
    assert_eq!(app.shell.focus(), Panel::Tasks);
    app.close_session_target(CloseTarget::Tab(handle));
    assert!(mine.leave().unwrap().is_empty());
    assert!(owned_launches(&temporary).is_empty());
    assert!(
        responsive,
        "{kind:?}: final Skill spawn blocked the next key"
    );
}
