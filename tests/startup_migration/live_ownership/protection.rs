pub(super) fn abandoned_launch(fixture: &Fixture) -> rusqlite::Connection {
    let mut ended = Command::new("true").spawn().unwrap();
    ended.wait().unwrap();
    let record = rusqlite::Connection::open(&record_files(fixture)[0]).unwrap();
    // Its TUI ended between "about to start the agent" and "started".
    record
        .execute(
            "INSERT INTO tuis VALUES ('7f3a5c21-0000-4000-8000-000000000001', 'w', 'family',
                '0.125.0', ?1, NULL, 'gone.lock', 1)",
            [ended.id()],
        )
        .unwrap();
    record
        .execute_batch(
            "INSERT INTO launches VALUES ('abcdef12-rest', '7f3a5c21-0000-4000-8000-000000000001',
                'w', NULL, 'Brain', 'main', 'codex', NULL, 'spawning', NULL, NULL, 1, 1, 1)",
        )
        .unwrap();

    record
}

#[test]
fn downgrading_waits_for_a_protected_conversation_and_changes_nothing_until_then() {
    let fixture = machine_with_a_record();
    let record = abandoned_launch(&fixture);
    let refused = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("family: brain server release codex launch:abcdef12"),
        "{stderr}"
    );
    assert!(stderr.contains("restart this computer"), "{stderr}");
    assert!(
        hooks_match(&fixture, "scripts"),
        "nothing may be restored yet"
    );

    // The same row without a started agent is proof that nothing runs.
    record
        .execute("UPDATE launches SET state = 'claimed'", [])
        .unwrap();
    for _ in 0..2 {
        succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
        assert!(hooks_match(&fixture, FROZEN));
        assert!(nothing_is_left(&fixture));
    }
}

#[test]
fn a_protected_session_has_an_exact_release_command_without_leaking_it_to_logs() {
    let fixture = machine_with_a_record();
    let record = abandoned_launch(&fixture);
    let name = "991133ee-private-native-session";
    record
        .execute("UPDATE launches SET native_id = ?1", [name])
        .unwrap();
    record
        .execute(
            "INSERT INTO claims VALUES ('codex',?1,'abcdef12-rest',1)",
            [name],
        )
        .unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains(&format!("family: brain server release codex {name}")),
        "{stderr}"
    );
    assert!(hooks_match(&fixture, "scripts"));
    let logs = std::fs::read_dir(fixture.home.join(".cache/brain/logs")).unwrap();
    let mut saw_migration = false;
    for log in logs {
        let path = log.unwrap().path();
        if path.is_file() {
            let contents = std::fs::read_to_string(path).unwrap();
            saw_migration |= contents.contains("installer handoff");
            assert!(
                !contents.contains(name),
                "private release command in diagnostic log"
            );
        }
    }
    assert!(saw_migration);
}

#[test]
fn a_known_guard_receives_a_stop_request_before_removal() {
    downgrade_with_guard(None);
}

#[test]
fn a_busy_writer_blocks_downgrade_before_a_guard_request() {
    downgrade_with_guard(Some("BEGIN IMMEDIATE"));
}

#[test]
fn a_busy_reader_blocks_downgrade_before_a_guard_request() {
    downgrade_with_guard(Some("BEGIN; SELECT count(*) FROM claims"));
}

fn downgrade_with_guard(contention: Option<&str>) {
    use brain::ownership::guard::Guards;
    use std::time::{Duration, Instant};
    let fixture = machine_with_a_record();
    let record = abandoned_launch(&fixture);
    record
        .execute_batch(
            "UPDATE launches SET agent_pid = (SELECT pid FROM tuis), state = 'running',
                    native_id = 'guarded';
             INSERT INTO claims VALUES ('codex', 'guarded', 'abcdef12-rest', 1)",
        )
        .unwrap();
    let guards = Guards::new(
        &fixture.home,
        &brain::ownership::process::boot_id().unwrap(),
    );
    let nonce = "abcdef12-rest";
    guards.create(nonce).unwrap();
    let lock = std::fs::File::open(guards.lock(nonce)).unwrap();
    fs2::FileExt::lock_exclusive(&lock).unwrap();
    if let Some(sql) = contention {
        let db = &record_files(&fixture)[0];
        let note = directories(&fixture)[1].join(db.with_extension("json").file_name().unwrap());
        let original = std::fs::read(db).unwrap();
        let witness = std::fs::read(&note).unwrap();
        record.execute_batch(sql).unwrap();
        assert!(!record.is_autocommit());

        let refused = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success(), "{stderr}");
        assert!(!guards.stop(nonce).exists(), "premature stop: {stderr}");
        assert!(stderr.contains("busy"), "{stderr}");
        assert!(std::fs::read(db).unwrap() == original);
        assert_eq!(std::fs::read(note).unwrap(), witness);
        assert!(hooks_match(&fixture, "scripts"));
        assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
        record.execute_batch("ROLLBACK").unwrap();
    }

    let guard = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(6);
        while !guards.stop(nonce).exists() {
            assert!(Instant::now() < deadline, "no guard stop request");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Recovery must release its transaction before waiting for this guard.
        record.busy_timeout(Duration::ZERO).unwrap();
        record.execute_batch("BEGIN EXCLUSIVE; ROLLBACK").unwrap();
        drop(lock);
    });

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    guard.join().unwrap();
    succeeded(&output);
    assert_eq!(stamp(&fixture), LAST_WITHOUT_OWNERSHIP);
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn an_inaccessible_witness_is_not_proof_of_absence_for_a_separate_registry() {
    use std::os::unix::fs::PermissionsExt as _;

    let mut fixture = machine_with_a_record();
    let [records, notes] = directories(&fixture);
    let registry = fixture.home.join("other-config/brain");
    std::fs::create_dir_all(&registry).unwrap();
    for entry in ["env.json", "migrations"] {
        std::fs::rename(
            fixture.xdg_config.join("brain").join(entry),
            registry.join(entry),
        )
        .unwrap();
    }
    fixture.xdg_config = fixture.home.join("other-config");
    std::fs::remove_dir_all(&records).unwrap();
    let parent = notes.parent().unwrap();
    let previous = std::fs::metadata(parent).unwrap().permissions();
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o000)).unwrap();
    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);
    std::fs::set_permissions(parent, previous).unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("Brain was not downgraded"), "{stderr}");
    assert!(hooks_match(&fixture, "scripts"));
    assert!(notes.join("lock").exists());
    assert!(!records.exists());
    assert_eq!(
        std::fs::read_to_string(registry.join("migrations/version"))
            .unwrap()
            .trim(),
        env!("CARGO_PKG_VERSION")
    );
}

fn assert_malformed_witness_preserves_launch(malformed: &[u8]) {
    let fixture = machine_with_a_record();
    let _record = abandoned_launch(&fixture);
    let file = &record_files(&fixture)[0];
    let note = directories(&fixture)[1].join(file.with_extension("json").file_name().unwrap());
    let original = std::fs::read(file).unwrap();
    std::fs::write(&note, malformed).unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("restart this computer"), "{stderr}");
    assert_eq!(std::fs::read(&note).unwrap(), malformed);
    assert_eq!(std::fs::read(file).unwrap(), original);
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
}

#[test]
fn a_missing_record_key_cannot_authorize_removal_of_a_protected_launch() {
    assert_malformed_witness_preserves_launch(br#"{"schema_version":1}"#);
}

#[test]
fn a_positional_witness_cannot_authorize_removal_of_a_protected_launch() {
    assert_malformed_witness_preserves_launch(b"[1,null]");
}

#[test]
fn a_duplicate_record_key_cannot_authorize_removal_of_a_protected_launch() {
    assert_malformed_witness_preserves_launch(
        br#"{"schema_version":1,"record":"other","record":null}"#,
    );
}

#[test]
fn a_protected_refusal_does_not_create_a_missing_witness_lock() {
    let fixture = machine_with_a_record();
    let record = abandoned_launch(&fixture);
    let lock = directories(&fixture)[1].join("lock");
    std::fs::remove_file(&lock).unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains("brain server release codex launch:abcdef12"),
        "{stderr}"
    );
    assert!(!lock.exists());
    assert!(hooks_match(&fixture, "scripts"));

    record
        .execute("UPDATE launches SET state = 'claimed'", [])
        .unwrap();
    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn an_existing_witness_lock_check_precedes_recovery() {
    let fixture = machine_with_a_record();
    let record = abandoned_launch(&fixture);
    record
        .execute("UPDATE launches SET state = 'claimed'", [])
        .unwrap();
    let lock = directories(&fixture)[1].join("lock");
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();
    let file = &record_files(&fixture)[0];
    let before = std::fs::read(file).unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    assert!(!output.status.success());
    assert!(hooks_match(&fixture, "scripts"));
    assert!(std::fs::read(file).unwrap() == before, "premature recovery");
}

#[test]
fn an_unproven_tui_refusal_does_not_create_a_missing_witness_lock() {
    let fixture = machine_with_a_record();
    let record = abandoned_launch(&fixture);
    record
        .execute("UPDATE tuis SET pid = ?1", [std::process::id()])
        .unwrap();
    let lock = directories(&fixture)[1].join("lock");
    std::fs::remove_file(&lock).unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    assert!(!output.status.success());
    assert!(!lock.exists());
    assert!(hooks_match(&fixture, "scripts"));
}

fn assert_orphan_blocks_removal(fixture: &Fixture, record: &rusqlite::Connection) {
    // The catalog alone no longer reports the missing relationship.
    assert!(
        !record
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    let file = &record_files(fixture)[0];
    let note = directories(fixture)[1].join(file.with_extension("json").file_name().unwrap());
    let original = std::fs::read(file).unwrap();
    let witness = std::fs::read(&note).unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("damaged"), "{stderr}");
    assert!(std::fs::read(file).unwrap() == original);
    assert_eq!(std::fs::read(note).unwrap(), witness);
    assert!(hooks_match(fixture, "scripts"));
    assert_eq!(stamp(fixture), env!("CARGO_PKG_VERSION"));
}

#[test]
fn an_orphan_launch_blocks_removal_without_a_declared_tui_foreign_key() {
    let fixture = machine_with_a_record();
    let record = abandoned_launch(&fixture);
    record
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             CREATE TABLE detached AS SELECT * FROM launches;
             DROP TABLE launches;
             ALTER TABLE detached RENAME TO launches;
             CREATE UNIQUE INDEX launch_key ON launches(launch_nonce);
             DELETE FROM tuis;
             UPDATE launches SET native_id = 'saved-session';
             INSERT INTO claims VALUES ('codex','saved-session','abcdef12-rest',1);",
        )
        .unwrap();
    assert_orphan_blocks_removal(&fixture, &record);
}

#[test]
fn an_orphan_claim_blocks_removal_without_a_declared_launch_foreign_key() {
    let fixture = machine_with_a_record();
    let record = abandoned_launch(&fixture);
    record
        .execute_batch(
            "UPDATE launches SET state = 'claimed';
             DROP TABLE claims;
             CREATE TABLE claims (
                 frontend TEXT NOT NULL, native_id TEXT NOT NULL,
                 launch_nonce TEXT NOT NULL, claimed_at INTEGER NOT NULL,
                 PRIMARY KEY (frontend, native_id)
             );
             CREATE INDEX claims_by_launch ON claims(launch_nonce);
             INSERT INTO claims VALUES ('codex','saved-session','missing-launch',1);",
        )
        .unwrap();
    assert_orphan_blocks_removal(&fixture, &record);
}
