fn witness_for(fixture: &Fixture, db: &Path) -> PathBuf {
    directories(fixture)[1].join(db.with_extension("json").file_name().unwrap())
}

#[test]
fn an_immutable_witness_blocks_removal_before_recovery() {
    blocked_downgrade(|fixture| {
        let note = witness_for(fixture, &record_files(fixture)[0]);
        while_flagged(&note, FileFlag::UF_IMMUTABLE, || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        })
    });
}

#[test]
fn an_immutable_record_blocks_removal_without_rewriting_the_witness() {
    let fixture = machine_with_a_record();
    let db = &record_files(&fixture)[0];
    let note = witness_for(&fixture, db);
    let before = fs::read(&note).unwrap();

    let output = while_flagged(db, FileFlag::UF_IMMUTABLE, || {
        fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
    });

    assert!(!output.status.success());
    assert_eq!(fs::read(&note).unwrap(), before);
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn an_immutable_guard_blocks_removal_before_recovery_or_lock_creation() {
    blocked_downgrade(|fixture| {
        let [records, notes] = directories(fixture);
        let lock = notes.join("lock");
        fs::remove_file(&lock).unwrap();
        let guards = records.join("earlier-boot.guards");
        fs::create_dir(&guards).unwrap();
        let guard = guards.join("unused.lock");
        fs::write(&guard, b"").unwrap();

        let output = while_flagged(&guard, FileFlag::UF_IMMUTABLE, || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        });

        assert!(!lock.exists(), "preflight must precede lock creation");
        output
    });
}

#[test]
fn an_unfinished_record_still_requires_a_removable_directory() {
    let fixture = machine_with_a_record();
    let db = &record_files(&fixture)[0];
    let note = witness_for(&fixture, db);
    let unfinished = br#"{"schema_version":1,"record":null}"#;
    fs::write(&note, unfinished).unwrap();

    let output = while_flagged(&record_directory(&fixture), FileFlag::UF_APPEND, || {
        fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
    });

    assert!(!output.status.success());
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(fs::read(note).unwrap(), unfinished);
    assert!(db.exists());
    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(nothing_is_left(&fixture));
}
