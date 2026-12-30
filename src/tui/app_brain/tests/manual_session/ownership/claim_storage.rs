use super::*;

#[test]
fn fresh_main_requires_usable_claim_storage_for_every_frontend() {
    for kind in AgentKind::ALL {
        for damage in [
            "DROP TABLE claims",
            "ALTER TABLE claims DROP COLUMN claimed_at",
        ] {
            let temporary = tempfile::tempdir_in("/tmp").unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
            conn.execute_batch(damage).unwrap();
            let before = std::fs::read(&mine.record_file().path).unwrap();
            let recording = TransportRecording::default();
            app.brain.replace_brain_transport(recording.transport());

            app.open_or_focus_brain(None);

            assert!(recording.launch_specs().is_empty(), "{kind:?}: {damage}");
            assert!(
                app.status
                    .error()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains("restart this computer")
            );
            assert_eq!(
                conn.query_row("SELECT COUNT(*) FROM launches", [], |row| row
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
            assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);
        }
    }
}

#[test]
fn prepared_main_requires_usable_claim_storage_even_without_a_native_id() {
    for kind in AgentKind::ALL {
        prepared_main_refuses(kind, "DROP TABLE claims");
    }
}

#[test]
fn prepared_main_cannot_substitute_its_original_conversation() {
    for kind in [AgentKind::Claude, AgentKind::Pi] {
        prepared_main_refuses(
            kind,
            "UPDATE launches SET native_id = 'substitute'; UPDATE claims SET native_id = 'substitute'",
        );
    }
}

fn prepared_main_refuses(kind: AgentKind, damage: &str) {
    let temporary = tempfile::tempdir_in("/tmp").unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, kind);
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    app.brain.use_real_async_workers_for_test();
    app.open_or_focus_brain(None);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while owned_launches(&temporary).is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "preparation did not claim"
        );
        std::thread::yield_now();
    }
    assert!(recording.launch_specs().is_empty());
    let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    conn.execute_batch(damage).unwrap();

    app.drain_pending_launches_for_test();

    assert!(recording.launch_specs().is_empty(), "{kind:?}: {damage}");
}
