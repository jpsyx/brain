fn abandoned_launch(fixture: &Fixture) -> rusqlite::Connection {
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
    use brain::ownership::guard::Guards;
    use std::time::{Duration, Instant};
    let fixture = machine_with_a_record();
    let record = abandoned_launch(&fixture);
    record
        .execute(
            "UPDATE launches SET agent_pid = (SELECT pid FROM tuis), state = 'running'",
            [],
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
    let guard = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(6);
        while !guards.stop(nonce).exists() {
            assert!(Instant::now() < deadline, "no guard stop request");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(lock);
    });

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    guard.join().unwrap();
    succeeded(&output);
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}
