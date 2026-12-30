use super::*;

#[test]
fn abandoned_unread_spawn_stops_its_owned_transport_before_dropping_the_bundle() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Pi);
    let recording = TransportRecording::default();
    let settled = prepare(&mut app, true, recording.transport());
    let target = settled.target.clone();
    app.dispatch_authorized_pending_launch(settled);
    custody::wait_until_unread(&app, &target);
    drop(app.next_manual_spawn(false).expect("ready handoff"));
    assert!(app.brain.has_retained_failed(&target));
    app.poll_pending_launches();
    assert_eq!(
        recording.shutdowns(),
        1,
        "abandoned possible child lost shutdown custody"
    );
    assert!(!recording.transport().is_alive());
    assert!(mine.leave().unwrap().is_empty());
}

#[test]
fn interrupted_unread_handoff_retains_failed_stop_and_exact_cleanup_for_the_next_tick() {
    use fs2::FileExt as _;
    for kind in AgentKind::ALL {
        for main in [true, false] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            recording.fail_next_shutdown("group still alive");
            let settled = prepare(&mut app, main, recording.transport());
            let target = settled.target.clone();
            app.dispatch_authorized_pending_launch(settled);
            custody::wait_until_unread(&app, &target);
            let bundle = std::fs::read_dir(app.context.workspace().paths().launches_dir())
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ready = app.next_manual_spawn(false).expect("ready handoff");
                panic!("interrupted before adoption");
            }));
            assert!(unwound.is_err());
            app.poll_pending_launches();
            assert_eq!(recording.shutdowns(), 1);
            assert!(recording.transport().is_alive());
            assert!(app.brain.has_retained_failed(&target));
            assert!(app.brain.preflight_pending_launch(&target).is_err());
            assert!(
                std::fs::File::open(bundle.join("owner.lock"))
                    .unwrap()
                    .try_lock_exclusive()
                    .is_err()
            );
            assert_eq!(
                app.services
                    .manual_sessions(&app.manual_session_scope())
                    .unwrap()
                    .len(),
                1
            );
            app.poll_pending_launches();
            assert_eq!(recording.shutdowns(), 2);
            assert!(!recording.transport().is_alive());
            assert!(app.brain.projected_handles().is_empty());
            assert!(!app.brain.has_retained_cleanups());
            assert!(!bundle.exists());
            assert!(
                app.services
                    .manual_sessions(&app.manual_session_scope())
                    .unwrap()
                    .is_empty()
            );
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

#[test]
fn dropping_an_app_before_runtime_assembly_drains_unread_manual_spawn() {
    for interrupted in [false, true] {
        drop_during_startup(interrupted);
    }
}

fn drop_during_startup(interrupted: bool) {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Pi);
    let recording = TransportRecording::default();
    let settled = prepare(&mut app, true, recording.transport());
    let target = settled.target.clone();
    app.dispatch_authorized_pending_launch(settled);
    custody::wait_until_unread(&app, &target);
    let db = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    if interrupted {
        drop(app.next_manual_spawn(false).expect("ready handoff"));
    }
    drop(app);
    assert_eq!(recording.shutdowns(), 1);
    assert!(!recording.transport().is_alive());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM manual_sessions", [], |row| row
            .get::<_, usize>(0))
            .unwrap(),
        0
    );
    assert!(mine.leave().unwrap().is_empty());
}
