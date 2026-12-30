//! Local blockers must not delay an unrelated terminal key.

use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::tui::action::GlobalAction;

const INPUT_LIMIT: Duration = Duration::from_secs(1);

fn drain_status(app: &mut App) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while app.services.ownership_work().receiver_status_pending() {
        app.tick_ownership();
        assert!(
            std::time::Instant::now() < deadline,
            "status did not finish"
        );
        std::thread::yield_now();
    }
}

fn navigate(app: &mut App) {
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
fn receiver_status_lookup_does_not_block_navigation() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let (entered, started) = mpsc::channel();
    let (release, proceed) = mpsc::channel();
    let (input, handled) = mpsc::channel();
    app.services.ownership_work().receiver_status_read = Some(Box::new(move || {
        entered.send(()).unwrap();
        proceed.recv().unwrap();
        Ok((true, "fixture status".to_owned()))
    }));
    let lookup = std::thread::spawn(move || {
        started.recv().unwrap();
        let responsive = handled.recv_timeout(INPUT_LIMIT).is_ok();
        release.send(()).unwrap();
        responsive
    });

    app.execute_global_action(GlobalAction::ShowReceiverServerStatus);
    navigate(&mut app);
    let _ = input.send(());

    assert!(lookup.join().unwrap(), "status lookup blocked the next key");
}

#[test]
fn stale_prepared_launch_drop_does_not_block_navigation() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.brain.use_real_async_workers_for_test();
        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());
        app.open_or_focus_brain(None);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let settled = loop {
            let mut ready = app.brain.poll_pending_launches();
            if let Some(settled) = ready.pop() {
                assert!(ready.is_empty());
                break settled;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "preparation timed out"
            );
            std::thread::yield_now();
        };
        assert!(settled.outcome.is_ok());
        app.brain.cancel_pending_target(&settled.target);
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let (input, handled) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            let responsive = handled.recv_timeout(INPUT_LIMIT).is_ok();
            conn.execute_batch("ROLLBACK").unwrap();
            responsive
        });

        app.dispatch_authorized_pending_launch(settled);
        navigate(&mut app);
        let _ = input.send(());

        assert!(
            writer.join().unwrap(),
            "{kind:?}: stale drop blocked the next key"
        );
        assert!(recording.launch_specs().is_empty());
        assert!(mine.leave().unwrap().is_empty());
        assert!(owned_launches(&temporary).is_empty());
    }
}

#[test]
fn receiver_status_discards_results_after_later_input_or_intent_refresh() {
    for cancel in ["key", "action", "refresh"] {
        for failed in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let cli = Cli::parse_from(["tasks"]);
            let mut app = test_app(&temporary, &cli, AgentKind::Claude);
            let (entered, started) = mpsc::channel();
            let (release, proceed) = mpsc::channel();
            app.services.ownership_work().receiver_status_read = Some(Box::new(move || {
                entered.send(()).unwrap();
                proceed.recv_timeout(Duration::from_secs(10)).unwrap();
                if failed {
                    anyhow::bail!("fixture read failed");
                }
                Ok((true, "old status".to_owned()))
            }));
            app.execute_global_action(GlobalAction::ShowReceiverServerStatus);
            started.recv_timeout(Duration::from_secs(10)).unwrap();
            match cancel {
                "key" => navigate(&mut app),
                "action" => app.execute_global_action(GlobalAction::ShowTasks),
                "refresh" => app.refresh_receiver_enabled(),
                _ => unreachable!(),
            }
            app.status
                .set_flash(crate::tui::modal_state::FlashKind::Info(
                    "later action".to_owned(),
                ));
            release.send(()).unwrap();
            drain_status(&mut app);
            assert!(!app.receiver.is_enabled(), "{cancel}: stale intent applied");
            assert!(
                matches!(app.status.flash(), Some(crate::tui::modal_state::FlashKind::Info(text)) if text == "later action"),
                "{cancel}: stale status applied"
            );
        }
    }
}

#[test]
fn receiver_status_keeps_only_the_latest_request_behind_a_busy_reader() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let (entered, started) = mpsc::channel();
    let (release, proceed) = mpsc::channel();
    app.services.ownership_work().receiver_status_read = Some(Box::new(move || {
        entered.send(()).unwrap();
        proceed.recv_timeout(Duration::from_secs(10)).unwrap();
        Ok((true, "old status".to_owned()))
    }));
    app.execute_global_action(GlobalAction::ShowReceiverServerStatus);
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    let called = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for title in ["superseded", "latest"] {
        let called = Arc::clone(&called);
        app.services.ownership_work().receiver_status_read = Some(Box::new(move || {
            called.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok((false, title.to_owned()))
        }));
        app.execute_global_action(GlobalAction::ShowReceiverServerStatus);
    }
    assert_eq!(called.load(std::sync::atomic::Ordering::SeqCst), 0);
    release.send(()).unwrap();
    drain_status(&mut app);
    assert_eq!(called.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!app.receiver.is_enabled());
    assert!(
        matches!(app.status.flash(), Some(crate::tui::modal_state::FlashKind::Info(text)) if text == "latest")
    );
}

#[test]
fn receiver_status_displays_current_success_and_failure() {
    for failed in [false, true] {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.services.ownership_work().receiver_status_read = Some(Box::new(move || {
            if failed {
                anyhow::bail!("fixture read failed");
            }
            Ok((true, "current status".to_owned()))
        }));
        app.execute_global_action(GlobalAction::ShowReceiverServerStatus);
        drain_status(&mut app);
        assert_eq!(app.receiver.is_enabled(), !failed);
        match app.status.flash().unwrap() {
            crate::tui::modal_state::FlashKind::Info(text) => assert_eq!(text, "current status"),
            crate::tui::modal_state::FlashKind::Error(text) => {
                assert_eq!(text, "receiver status failed: fixture read failed");
            }
        }
    }
}
