const FILE_DENIAL: &str = "everyone deny delete,file_inherit,only_inherit";
const NESTED_DENIAL: &str = "everyone deny delete,file_inherit,directory_inherit,only_inherit";

struct FixtureAcl<'a>(&'a Path);

impl Drop for FixtureAcl<'_> {
    fn drop(&mut self) {
        // Even a failed migration can leave an undeletable temporary sibling.
        if !self.0.exists() {
            return;
        }
        let cleanup = Command::new("/bin/chmod").arg("-RN").arg(self.0).output();
        if !std::thread::panicking() {
            succeeded(&cleanup.unwrap());
        }
    }
}

fn with_acl(fixture: &Fixture, path: &Path, entry: &str, run: impl FnOnce() -> Output) -> Output {
    with_rules(fixture, path, &[entry], run)
}

fn with_rules(
    fixture: &Fixture,
    path: &Path,
    entries: &[&str],
    run: impl FnOnce() -> Output,
) -> Output {
    let target = path.canonicalize().unwrap();
    assert!(
        [&fixture.home, &fixture.work]
            .into_iter()
            .any(|root| target.starts_with(root.canonicalize().unwrap()))
    );
    let _cleanup = FixtureAcl(path);
    for (index, entry) in entries.iter().enumerate() {
        succeeded(
            &Command::new("/bin/chmod")
                .args(["+a#", &index.to_string(), entry])
                .arg(path)
                .output()
                .unwrap(),
        );
    }
    run()
}

#[test]
fn an_inherited_stamp_denial_blocks_downgrade_before_recovery() {
    blocked_downgrade(|fixture| {
        let directory = fixture.xdg_config.join("brain/migrations");
        let output = with_acl(fixture, &directory, FILE_DENIAL, || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        });
        assert_eq!(fs::read_dir(directory).unwrap().count(), 1, "stamp debris");
        output
    });
}

#[test]
fn an_inherited_witness_denial_blocks_downgrade_before_recovery() {
    blocked_downgrade(|fixture| {
        let directory = &directories(fixture)[1];
        let output = with_acl(fixture, directory, FILE_DENIAL, || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        });
        assert_eq!(fs::read_dir(directory).unwrap().count(), 2, "note debris");
        output
    });
}

#[test]
fn inherited_denial_in_the_second_settings_directory_blocks_explicit_upgrade() {
    let fixture = machine_on_the_last_release();
    let directory = fixture.work.join(".claude");
    fs::create_dir(&directory).unwrap();

    let output = with_acl(&fixture, &directory, FILE_DENIAL, || explicit_up(&fixture));

    assert!(fs::read_dir(directory).unwrap().next().is_none());
    assert_upgrade_refused(&fixture, &output);
}

#[test]
fn inheritance_through_a_missing_directory_blocks_ordinary_upgrade_before_creation() {
    let fixture = machine_on_the_last_release();

    let output = with_acl(&fixture, &fixture.work, NESTED_DENIAL, || {
        fixture.run(&["workspace", "list"])
    });

    assert!(!fixture.work.join(".claude").exists());
    assert_upgrade_refused(&fixture, &output);
}

#[test]
fn an_inherited_directory_rule_can_block_renames_in_a_missing_parent() {
    let fixture = machine_on_the_last_release();
    let output = with_acl(
        &fixture,
        &fixture.work,
        "everyone deny delete_child,directory_inherit,only_inherit",
        || explicit_up(&fixture),
    );

    assert!(!fixture.work.join(".claude").exists());
    assert_upgrade_refused(&fixture, &output);
}

#[test]
fn exact_settings_are_untouched_under_an_inherited_denial() {
    let fixture = machine_with_a_record();
    let directory = fixture.work.join(".claude");
    fs::remove_file(fixture.family.join(".brain/hooks").join(HOOKS[0])).unwrap();

    succeeded(&with_acl(&fixture, &directory, FILE_DENIAL, || {
        explicit_up(&fixture)
    }));

    assert!(hooks_match(&fixture, "scripts"));
}

#[test]
fn valid_inheritance_still_allows_required_writes() {
    for entry in [
        "everyone allow delete,file_inherit,only_inherit",
        "everyone deny writeattr,file_inherit,only_inherit",
        "user:root deny delete,file_inherit,only_inherit",
    ] {
        let fixture = machine_on_the_last_release();
        let directory = fixture.work.join(".claude");
        fs::create_dir(&directory).unwrap();
        succeeded(&with_acl(&fixture, &directory, entry, || {
            explicit_up(&fixture)
        }));
        assert!(directory.join("settings.json").is_file());
    }
}

#[test]
fn inheritance_stopping_at_a_missing_directory_allows_its_files() {
    for entry in [
        FILE_DENIAL,
        "everyone deny delete,file_inherit,directory_inherit,only_inherit,limit_inherit",
    ] {
        let fixture = machine_with_a_record();
        let parent = fixture.work.join(".brain");
        fs::remove_dir_all(parent.join("hooks")).unwrap();
        succeeded(&with_acl(&fixture, &parent, entry, || {
            explicit_up(&fixture)
        }));
        assert!(hooks_match(&fixture, "scripts"));
    }
}

#[test]
fn an_inherited_journal_denial_blocks_downgrade_before_claim_recovery() {
    blocked_downgrade(|fixture| {
        let directory = &record_directory(fixture);
        let output = with_acl(fixture, directory, FILE_DENIAL, || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        });
        assert_eq!(
            fs::read_dir(directory).unwrap().count(),
            1,
            "journal debris"
        );
        output
    });
}

#[test]
fn a_denied_ordinary_stamp_waits_for_retry_without_leaving_a_temporary_file() {
    let fixture = machine_on_the_last_release();
    let directory = fixture.xdg_config.join("brain/migrations");

    succeeded(&with_acl(&fixture, &directory, FILE_DENIAL, || {
        fixture.run(&["workspace", "list"])
    }));

    assert_eq!(stamp(&fixture), LAST_WITHOUT_OWNERSHIP);
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(record_files(&fixture).len(), 1);
    succeeded(&fixture.run(&["workspace", "list"]));
    assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
}

fn deferred_creation(ancestor: &str, entries: &[&str]) {
    // A reconciled workspace keeps unrelated first-time skill installs out
    // of the cache directory whose inheritance is under test.
    let fixture = machine_with_a_record();
    for directory in directories(&fixture) {
        fs::remove_dir_all(directory).unwrap();
    }
    let parent = fixture.home.join(ancestor);

    succeeded(&with_rules(&fixture, &parent, entries, || {
        fixture.run(&["workspace", "list"])
    }));

    assert!(nothing_is_left(&fixture));
    assert!(hooks_match(&fixture, "scripts"));
    succeeded(&fixture.run(&["workspace", "list"]));
    creation::assert_current_record(&fixture);
}

#[test]
fn a_denied_first_witness_waits_for_retry_without_leaving_a_partial_record() {
    deferred_creation(".config/brain", &[NESTED_DENIAL]);
}

#[test]
fn a_denied_first_journal_waits_for_retry_without_leaving_a_partial_record() {
    deferred_creation(".cache/brain", &[NESTED_DENIAL]);
}

#[test]
fn an_empty_record_needs_no_recovery_journal() {
    let fixture = machine_with_a_record();
    let folder = record_directory(&fixture);
    succeeded(&with_acl(&fixture, &folder, FILE_DENIAL, || {
        fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
    }));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn a_limited_search_grant_stops_before_a_second_missing_directory() {
    let fixture = machine_with_a_record();
    let missing = fixture.work.join(".brain");
    fs::remove_dir_all(&missing).unwrap();
    let first = fixture.family.join(".brain/hooks").join(HOOKS[0]);
    fs::remove_file(&first).unwrap();
    let entries = [
        "everyone allow search,directory_inherit,only_inherit,limit_inherit",
        "everyone deny search,directory_inherit,only_inherit",
    ];

    let output = with_rules(&fixture, &fixture.work, &entries, || explicit_up(&fixture));

    assert!(!output.status.success());
    assert!(!first.exists(), "the first workspace changed");
    assert!(!missing.exists(), "the second workspace changed");
}

#[test]
fn an_inherited_file_delete_grant_allows_renaming_under_a_directory_denial() {
    let fixture = machine_with_a_record();
    let parent = fixture.work.join(".brain");
    fs::remove_dir_all(parent.join("hooks")).unwrap();
    let entries = [
        "everyone deny delete_child,directory_inherit,only_inherit",
        "everyone allow delete,file_inherit,directory_inherit,only_inherit",
    ];

    succeeded(&with_rules(&fixture, &parent, &entries, || {
        explicit_up(&fixture)
    }));
    assert!(hooks_match(&fixture, "scripts"));
}

mod access {
    use super::*;

    include!("access.rs");
}

mod rename {
    use super::*;

    include!("rename.rs");
}

mod recovery {
    use super::*;

    include!("recovery.rs");
}
