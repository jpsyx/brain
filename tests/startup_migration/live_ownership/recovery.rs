use std::sync::mpsc;
use std::time::Duration;

use brain::ownership::guard::Guards;

const NONCE: &str = "abcdef12-rest";

fn guarded_launch(fixture: &Fixture) -> Guards {
    let record = protection::abandoned_launch(fixture);
    record
        .execute_batch(
            "UPDATE launches SET agent_pid = (SELECT pid FROM tuis), state = 'running';
             INSERT INTO launches
                 SELECT 'first', tui_id, workspace_id, NULL, 'Other', 'additional', 'codex',
                        NULL, 'claimed', NULL, NULL, 1, 1, 1 FROM launches;
             UPDATE launches SET rowid = 0 WHERE launch_nonce = 'first';",
        )
        .unwrap();
    let guards = Guards::new(
        &fixture.home,
        &brain::ownership::process::boot_id().unwrap(),
    );
    guards.create(NONCE).unwrap();
    guards
}

// Hold a real fixture lock until the stop request arrives or the migration
// returns. No actual guard, agent or process group is started.
fn downgrade(fixture: &Fixture, guards: &Guards) -> (Output, bool) {
    let lock = fs::File::open(guards.lock(NONCE)).unwrap();
    fs2::FileExt::lock_exclusive(&lock).unwrap();
    let stop = guards.stop(NONCE);
    std::thread::scope(|scope| {
        let (finished, done) = mpsc::channel::<()>();
        let guard = scope.spawn(move || {
            let _held = lock;
            loop {
                if stop.exists() {
                    return true;
                }
                if done.recv_timeout(Duration::from_millis(5))
                    != Err(mpsc::RecvTimeoutError::Timeout)
                {
                    return stop.exists();
                }
            }
        });
        let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);
        drop(finished);
        (output, guard.join().unwrap())
    })
}

fn blocked_guard_recovery(restrict: impl FnOnce(&Fixture, &Guards) -> (PathBuf, &'static str)) {
    let fixture = machine_with_a_record();
    let guards = guarded_launch(&fixture);
    let db = &record_files(&fixture)[0];
    let (target, rule) = restrict(&fixture, &guards);
    let note = directories(&fixture)[1].join(db.with_extension("json").file_name().unwrap());
    let original = fs::read(db).unwrap();
    let witness = fs::read(&note).unwrap();
    let mut requested = false;
    let output = with_acl(&fixture, &target, rule, || {
        let (output, observed) = downgrade(&fixture, &guards);
        requested = observed;
        output
    });

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(!requested, "guard saw a premature stop request: {stderr}");
    assert!(
        !guards.stop(NONCE).exists(),
        "stop file left behind: {stderr}"
    );
    assert!(guards.lock(NONCE).is_file());
    assert!(fs::read(db).unwrap() == original, "early cleanup: {stderr}");
    assert_eq!(fs::read(note).unwrap(), witness);
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));

    let (retry, observed) = downgrade(&fixture, &guards);
    succeeded(&retry);
    assert!(observed);
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn an_undeletable_stop_file_blocks_all_recovery_before_the_request() {
    blocked_guard_recovery(|_, guards| (guards.lock(NONCE).parent().unwrap().into(), FILE_DENIAL));
}

#[test]
fn a_guard_must_be_able_to_stat_a_new_stop_file() {
    blocked_guard_recovery(|_, guards| {
        (
            guards.lock(NONCE).parent().unwrap().into(),
            "everyone deny readattr,file_inherit,only_inherit",
        )
    });
}

#[test]
fn a_guard_directory_must_allow_creating_the_new_request() {
    blocked_guard_recovery(|_, guards| {
        (
            guards.lock(NONCE).parent().unwrap().into(),
            "everyone deny add_file",
        )
    });
}

#[test]
fn an_unused_guard_directory_needs_no_new_stop_file() {
    let fixture = machine_with_a_record();
    let guards = guarded_launch(&fixture);
    let directory = guards.lock(NONCE);
    let output = with_acl(&fixture, directory.parent().unwrap(), FILE_DENIAL, || {
        fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
    });
    succeeded(&output);
    assert!(nothing_is_left(&fixture));
}

#[test]
fn observing_a_stop_request_needs_no_file_contents() {
    let fixture = machine_with_a_record();
    let guards = guarded_launch(&fixture);
    let directory = guards.lock(NONCE);
    let output = with_acl(
        &fixture,
        directory.parent().unwrap(),
        "everyone deny read,write,file_inherit,only_inherit",
        || {
            let (output, observed) = downgrade(&fixture, &guards);
            assert!(observed, "{}", String::from_utf8_lossy(&output.stderr));
            output
        },
    );
    succeeded(&output);
    assert!(nothing_is_left(&fixture));
}

fn guard_first(fixture: &Fixture) -> PathBuf {
    // With an earlier unguarded launch, its failed DELETE would mask the
    // premature stop request we need to detect.
    let db = record_files(fixture).remove(0);
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute("DELETE FROM launches WHERE launch_nonce = 'first'", [])
        .unwrap();
    db
}

#[test]
fn sqlite_read_only_fallback_blocks_guard_requests_before_recovery() {
    blocked_guard_recovery(|fixture, _| (guard_first(fixture), "everyone deny write"));
}

#[test]
fn a_read_only_existing_rollback_journal_blocks_guard_requests() {
    blocked_guard_recovery(|fixture, _| {
        let journal = guard_first(fixture).with_extension("db-journal");
        fs::write(&journal, b"").unwrap();
        (journal, "everyone deny write")
    });
}

#[test]
fn an_empty_record_needs_no_sqlite_write_access() {
    let fixture = machine_with_a_record();
    let db = &record_files(&fixture)[0];
    let output = with_acl(&fixture, db, "everyone deny write", || {
        fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
    });
    succeeded(&output);
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn an_invalid_existing_stop_file_blocks_cleanup_of_earlier_claims() {
    let fixture = machine_with_a_record();
    let guards = guarded_launch(&fixture);
    let db = &record_files(&fixture)[0];
    let original = fs::read(db).unwrap();
    let lock = fs::File::open(guards.lock(NONCE)).unwrap();
    fs2::FileExt::lock_exclusive(&lock).unwrap();
    fs::create_dir(guards.stop(NONCE)).unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);
    assert!(!output.status.success());
    assert!(fs::read(db).unwrap() == original, "premature cleanup");
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
}
