const DENY_READ: &str = "everyone deny read,file_inherit,only_inherit";
const NESTED_READ: &str = "everyone deny read,file_inherit,directory_inherit,only_inherit";

#[test]
fn unreadable_new_settings_block_explicit_upgrade_before_either_workspace_changes() {
    let fixture = machine_on_the_last_release();
    let directory = fixture.work.join(".claude");
    fs::create_dir(&directory).unwrap();
    let output = with_acl(&fixture, &directory, DENY_READ, || explicit_up(&fixture));

    assert_upgrade_refused(&fixture, &output);
    assert!(directory.join("settings.json").is_file());
}

#[test]
fn a_read_denial_propagates_to_settings_below_a_missing_directory() {
    let fixture = machine_on_the_last_release();
    let output = with_acl(&fixture, &fixture.work, NESTED_READ, || {
        explicit_up(&fixture)
    });

    assert!(!fixture.work.join(".codex").exists());
    assert_upgrade_refused(&fixture, &output);
}

#[test]
fn newly_unreadable_hooks_block_downgrade_before_recovery() {
    blocked_downgrade(|fixture| {
        let directory = fixture.work.join(".brain/hooks");
        with_acl(fixture, &directory, DENY_READ, || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        })
    });
}

#[test]
fn an_unreadable_new_stamp_blocks_handoff_before_recovery() {
    blocked_downgrade(|fixture| {
        let directory = fixture.xdg_config.join("brain/migrations");
        with_acl(fixture, &directory, DENY_READ, || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        })
    });
}

#[test]
fn an_ordinary_stamp_stays_readable_until_a_retry() {
    let fixture = machine_on_the_last_release();
    let directory = fixture.xdg_config.join("brain/migrations");
    succeeded(&with_acl(&fixture, &directory, DENY_READ, || {
        succeeded(&fixture.run(&["workspace", "list"]));
        fixture.run(&["workspace", "list"])
    }));

    assert_eq!(stamp(&fixture), LAST_WITHOUT_OWNERSHIP);
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
    succeeded(&fixture.run(&["workspace", "list"]));
    assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
}

#[test]
fn an_unreadable_first_database_waits_for_retry() {
    deferred_creation(".cache/brain", &[NESTED_READ]);
}

#[test]
fn an_unreadable_first_witness_waits_for_retry() {
    deferred_creation(".config/brain", &[NESTED_READ]);
}

#[test]
fn an_unwritable_witness_lock_waits_for_retry() {
    // The directory can create files, but the lock cannot be opened again.
    deferred_creation(
        ".config/brain",
        &[
            "everyone allow add_file,directory_inherit,only_inherit",
            "everyone deny write,file_inherit,directory_inherit,only_inherit",
        ],
    );
}

#[test]
fn an_unwritable_first_database_waits_for_retry() {
    deferred_creation(
        ".cache/brain",
        &[
            "everyone allow add_file,directory_inherit,only_inherit",
            "everyone deny write,file_inherit,directory_inherit,only_inherit",
        ],
    );
}

#[test]
fn a_first_read_grant_still_allows_new_settings() {
    let fixture = machine_on_the_last_release();
    let directory = fixture.work.join(".claude");
    fs::create_dir(&directory).unwrap();
    let entries = ["everyone allow read,file_inherit,only_inherit", DENY_READ];
    succeeded(&with_rules(&fixture, &directory, &entries, || {
        succeeded(&explicit_up(&fixture));
        fixture.run(&["workspace", "list"])
    }));
    assert!(directory.join("settings.json").is_file());
}

#[test]
fn unrelated_file_rights_and_limited_inheritance_do_not_block_settings() {
    for entry in [
        "everyone deny execute,append,write,file_inherit,only_inherit",
        "user:root deny read,file_inherit,only_inherit",
        "everyone deny read,directory_inherit,only_inherit,limit_inherit",
    ] {
        let fixture = machine_with_a_record();
        let directory = fixture.work.join(".claude");
        fs::remove_file(directory.join("settings.json")).unwrap();
        succeeded(&with_acl(&fixture, &directory, entry, || {
            succeeded(&explicit_up(&fixture));
            fixture.run(&["workspace", "list"])
        }));
        assert!(directory.join("settings.json").is_file());
    }
}

fn blocked_metadata(entries: &[&str]) {
    let fixture = machine_on_the_last_release();
    let directory = fixture.work.join(".codex");
    fs::create_dir(&directory).unwrap();
    let output = with_rules(&fixture, &directory, entries, || {
        let result = explicit_up(&fixture);
        // Unlink first so a failed assertion cannot leave an uninspectable fixture.
        let removed = fs::remove_file(directory.join("hooks.json"));
        assert_eq!(removed.unwrap_err().kind(), std::io::ErrorKind::NotFound);
        result
    });
    assert_upgrade_refused(&fixture, &output);
}

#[test]
fn file_metadata_must_remain_inspectable_after_rename() {
    blocked_metadata(&["everyone deny readattr,file_inherit,only_inherit"]);
    blocked_metadata(&["everyone deny readsecurity,file_inherit,only_inherit"]);
}

#[test]
fn a_metadata_grant_must_cover_the_stat_request_before_a_denial() {
    blocked_metadata(&[
        "everyone allow readattr,file_inherit,only_inherit",
        "everyone deny readattr,file_inherit,only_inherit",
    ]);
}

#[test]
fn an_existing_witness_lock_needs_no_inherited_write_grant_on_retry() {
    let (fixture, _, note) = creation::interrupted_creation();
    let folder = note.parent().unwrap();
    let entry = "everyone deny write,file_inherit,only_inherit";

    succeeded(&with_acl(&fixture, folder, entry, || {
        fixture.run(&["workspace", "list"])
    }));

    creation::assert_current_record(&fixture);
}
