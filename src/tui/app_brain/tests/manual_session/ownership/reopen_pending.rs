use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

const PROMPT: &str = "preserve this explicit Main request exactly once";

mod cancellation;
mod grant_failure;

#[test]
fn exited_main_prompt_survives_busy_ownership_writer() {
    reopen_after_busy(false, Some(PROMPT), Panel::Tasks);
}

#[test]
fn exited_main_prompt_survives_busy_maintenance_mutex() {
    reopen_after_busy(true, Some(PROMPT), Panel::Tasks);
}

#[test]
fn exited_main_promptless_open_survives_busy_ownership_writer() {
    reopen_after_busy(false, None, Panel::Tasks);
}

#[test]
fn exited_main_promptless_open_survives_busy_maintenance_mutex() {
    reopen_after_busy(true, None, Panel::Tasks);
}

#[test]
fn explicit_reopen_still_focuses_main_without_intervening_navigation() {
    reopen_after_busy(false, None, Panel::Brain);
}

fn reopen_after_busy(maintenance: bool, prompt: Option<&str>, expected_focus: Panel) {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let old = TransportRecording::default();
        app.brain.replace_brain_transport(old.transport());
        assert!(app.open_or_focus_brain(None));
        let handle = app
            .brain
            .admissions()
            .handle_for_tab(BrainTab::Main)
            .unwrap();
        let old_specs = old.launch_specs();
        let nonce = environment_value(&old_specs[0], "BRAIN_LAUNCH_NONCE");
        let replacement = TransportRecording::default();
        app.brain.replace_brain_transport(replacement.transport());
        app.brain.use_real_async_workers_for_test();
        old.set_alive(false);
        if expected_focus == Panel::Brain {
            app.focus_tasks();
        }

        let accepted = while_busy(&mine, maintenance, || {
            let accepted = app.open_or_focus_brain(prompt);
            assert!(app.brain.has_retained_cleanups());
            assert_eq!(
                app.brain.admissions().handle_for_tab(BrainTab::Main),
                Some(handle)
            );
            assert!(app.brain.is_main_closing());
            assert!(old.inputs().is_empty());
            assert!(replacement.launch_specs().is_empty());
            app.poll_pending_launches();
            if expected_focus == Panel::Tasks {
                next_search_key(&mut app);
            }
            accepted
        });

        assert!(
            owned_launches(&temporary)
                .iter()
                .any(|row| row.launch_nonce == nonce)
        );
        settle(&mut app);
        let specs = replacement.launch_specs();
        assert_eq!(specs.len(), 1, "{kind:?}: explicit reopen intent was lost");
        assert!(accepted, "deferred explicit request must be accepted");
        assert_eq!(
            specs[0].command.matches(PROMPT).count(),
            usize::from(prompt.is_some())
        );
        assert!(replacement.inputs().is_empty());
        assert!(old.inputs().is_empty());
        let new_handle = app
            .brain
            .admissions()
            .handle_for_tab(BrainTab::Main)
            .unwrap();
        assert_ne!(new_handle, handle);
        let next_nonce = environment_value(&specs[0], "BRAIN_LAUNCH_NONCE");
        assert_ne!(next_nonce, nonce);
        let rows = owned_launches(&temporary);
        let row = rows
            .iter()
            .find(|row| row.launch_nonce == next_nonce)
            .unwrap();
        assert_eq!(
            (row.frontend, row.role, row.state),
            (kind, SessionRole::Main, LaunchState::Spawning)
        );
        assert_eq!(app.shell.focus(), expected_focus);
        if expected_focus == Panel::Tasks {
            assert!(app.tasks.is_searching());
        }
        for _ in 0..4 {
            app.poll_pending_launches();
        }
        assert_eq!(replacement.launch_specs().len(), 1);
        assert!(app.shutdown_agent_controllers().is_empty());
        assert!(mine.leave().unwrap().is_empty());
    }
}

struct WriterOnStop {
    path: std::path::PathBuf,
    writer: Option<mpsc::Sender<rusqlite::Connection>>,
}

impl crate::agent::AgentTransport for WriterOnStop {
    fn spawn(&mut self, _: &crate::agent::LaunchSpec) -> Result<(), crate::agent::AgentError> {
        Ok(())
    }

    fn send(&mut self, _: crate::agent::InputSequence) -> Result<(), crate::agent::AgentError> {
        panic!("cannot deliver to the exited controller")
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        false
    }

    fn shutdown(&mut self) -> Result<(), crate::agent::AgentError> {
        if let Some(sender) = self.writer.take() {
            let db = rusqlite::Connection::open(&self.path).unwrap();
            db.execute_batch("BEGIN IMMEDIATE").unwrap();
            sender.send(db).unwrap();
        }
        Ok(())
    }
}

#[test]
fn contention_after_transport_exit_reopens_once_when_the_lease_settles() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let (sender, writer) = mpsc::channel();
        app.brain.replace_brain_transport(Box::new(WriterOnStop {
            path: mine.record_file().path.clone(),
            writer: Some(sender),
        }));
        assert!(app.open_or_focus_brain(None));
        let replacement = TransportRecording::default();
        app.brain.replace_brain_transport(replacement.transport());
        app.brain.use_real_async_workers_for_test();
        let accepted = app.open_or_focus_brain(Some(PROMPT));
        let held = writer.try_recv().unwrap();
        app.poll_pending_launches();
        assert!(app.brain.has_retained_cleanups());
        assert!(replacement.launch_specs().is_empty());
        next_search_key(&mut app);
        drop(held);
        settle(&mut app);
        assert_eq!(replacement.launch_specs().len(), 1, "{kind:?}");
        assert!(accepted);
        assert!(replacement.launch_specs()[0].command.contains(PROMPT));
        assert!(app.shutdown_agent_controllers().is_empty());
        assert!(mine.leave().unwrap().is_empty());
    }
}

fn next_search_key(app: &mut App) {
    app.focus_tasks();
    crate::tui::event_loop::update_application(
        app,
        &Event::Key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE)),
    );
    assert!(app.tasks.is_searching());
}

fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.brain.has_retained_cleanups() || app.brain.has_pending_launches() {
        app.poll_pending_launches();
        assert!(
            Instant::now() < deadline,
            "Main cleanup or launch did not settle"
        );
        std::thread::yield_now();
    }
}

fn while_busy(
    mine: &crate::ownership::handle::Ownership,
    maintenance: bool,
    action: impl FnOnce() -> bool,
) -> bool {
    let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let worker = maintenance.then(|| {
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
    let accepted = action();
    let _ = input.send(());
    let responsive = release.join().unwrap();
    if let Some(worker) = worker {
        worker.join().unwrap().unwrap();
    }
    assert!(responsive, "Main reopen blocked the actual next search key");
    accepted
}
