use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

#[test]
fn renaming_a_live_tab_does_not_wait_for_an_ownership_writer() {
    responsive_rename(false);
}

#[test]
fn renaming_a_live_tab_does_not_wait_for_the_shared_ownership_mutex() {
    responsive_rename(true);
}

fn responsive_rename(maintenance: bool) {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.brain
            .replace_manual_transport(TransportRecording::default().transport());
        app.start_manual_session(name("Taxes"));
        let tab = active_additional(&app);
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
                    "maintenance did not reach the writer"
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

        app.rename_manual_session(tab, &name("Ledger")).unwrap();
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
        assert!(responsive, "{kind:?}: rename blocked the next key");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.tick_ownership();
            let row = owned_launches(&temporary).remove(0);
            assert_eq!(row.launch_nonce, original.launch_nonce);
            if row.tab_title == "Ledger" {
                break;
            }
            assert!(Instant::now() < deadline, "title was not published");
            std::thread::yield_now();
        }
        assert_eq!(
            app.services
                .manual_sessions(&interactive_scope(&app))
                .unwrap()[0]
                .name
                .as_str(),
            "Ledger"
        );
        // The title commit is visible before the maintenance worker finishes.
        super::recovery::tick_until(&mut app, |app| {
            !app.services.ownership_maintenance_pending_for_test()
        });
        app.close_manual_session(tab);
        assert!(mine.leave().unwrap().is_empty());
    }
}
