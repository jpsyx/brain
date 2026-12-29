const LAST_WITHOUT_OWNERSHIP: &str = "0.124.0";
const HOOKS: [&str; 4] = [
    "agent_session_start_hook.py",
    "agent_session_stop_hook.py",
    "receiver_observation_bridge.py",
    "pi_brain_extension.ts",
];

fn repository(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// Whether every workspace holds exactly the hooks in `source`.
fn hooks_match(fixture: &Fixture, source: &str) -> bool {
    [&fixture.family, &fixture.work].iter().all(|root| {
        HOOKS.iter().all(|name| {
            std::fs::read(root.join(".brain/hooks").join(name)).unwrap()
                == std::fs::read(repository(source).join(name)).unwrap()
        })
    })
}

const FROZEN: &str = "src/startup_migration/assets/v0_124_0";

fn succeeded(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn record_directory(fixture: &Fixture) -> PathBuf {
    fixture.home.join(".cache/brain/ownership")
}

/// The record's directory and that of the notes about it.
fn directories(fixture: &Fixture) -> [PathBuf; 2] {
    [
        record_directory(fixture),
        fixture.home.join(".config/brain/ownership"),
    ]
}

fn nothing_is_left(fixture: &Fixture) -> bool {
    directories(fixture).iter().all(|path| !path.exists())
}

fn record_files(fixture: &Fixture) -> Vec<PathBuf> {
    std::fs::read_dir(record_directory(fixture))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "db"))
        .collect()
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Seed the epoch-four machine independently of this release's reverse migration.
fn machine_on_the_last_release() -> Fixture {
    let fixture = Fixture::new();
    let config = fixture.xdg_config.join("brain");
    let registry = config.join("env.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
    doc["schema_version"] = json!(5);
    std::fs::write(registry, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    std::fs::create_dir_all(config.join("migrations")).unwrap();
    std::fs::write(config.join("migrations/version"), LAST_WITHOUT_OWNERSHIP).unwrap();
    for root in [&fixture.family, &fixture.work] {
        let hooks = root.join(".brain/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        for name in HOOKS {
            std::fs::copy(repository(FROZEN).join(name), hooks.join(name)).unwrap();
        }
    }
    fixture
}

fn machine_with_a_record() -> Fixture {
    let fixture = Fixture::new();
    succeeded(&fixture.run(&["workspace", "list"]));
    assert_eq!(record_files(&fixture).len(), 1);
    fixture
}

#[test]
fn upgrading_installs_the_claiming_hooks_and_a_private_record() {
    let fixture = machine_on_the_last_release();

    succeeded(&fixture.run(&["workspace", "list"]));

    assert!(hooks_match(&fixture, "scripts"));
    for directory in directories(&fixture) {
        assert_eq!(mode(&directory), 0o700);
    }
    let files = record_files(&fixture);
    assert_eq!(files.len(), 1, "one record per boot: {files:?}");
    assert_eq!(mode(&files[0]), 0o600);

    let note = directories(&fixture)[1].join(files[0].with_extension("json").file_name().unwrap());
    let identity = std::fs::read(&note).unwrap();
    assert_eq!(mode(&note), 0o600);
    std::fs::remove_file(fixture.work.join(".brain/hooks").join(HOOKS[3])).unwrap();
    succeeded(&fixture.run(&["workspace", "list"]));
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(std::fs::read(note).unwrap(), identity);
    assert_eq!(record_files(&fixture), files);
}

#[test]
fn an_edited_hook_stops_the_upgrade_before_anything_changes() {
    let fixture = machine_on_the_last_release();
    let edited = fixture.work.join(".brain/hooks/agent_session_stop_hook.py");
    std::fs::write(&edited, "# my own edit\n").unwrap();

    let output = fixture.run(&["workspace", "list"]);

    assert!(!output.status.success());
    assert!(nothing_is_left(&fixture));
    assert_eq!(std::fs::read_to_string(&edited).unwrap(), "# my own edit\n");
    assert_eq!(
        std::fs::read(fixture.family.join(".brain/hooks").join(HOOKS[0])).unwrap(),
        std::fs::read(repository(FROZEN).join(HOOKS[0])).unwrap(),
        "the other workspace must not be half upgraded"
    );
}

mod protection {
    use super::*;

    include!("live_ownership/protection.rs");
}

#[test]
fn a_lost_record_is_neither_replaced_nor_downgraded_until_the_next_boot() {
    let fixture = machine_with_a_record();
    let [records, notes] = directories(&fixture);
    std::fs::remove_dir_all(&records).unwrap();
    std::fs::remove_file(notes.join("lock")).unwrap();

    // Commands that start no agent work as before.
    succeeded(&fixture.run(&["workspace", "list"]));
    assert!(!records.exists(), "a lost record is not replaced");
    let refused = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("Brain was not downgraded"), "{stderr}");
    assert!(stderr.contains("restart this computer"), "{stderr}");
    assert!(hooks_match(&fixture, "scripts"));

    assert!(
        !notes.join("lock").exists(),
        "a lost record stays untouched"
    );
    // After a restart the note is one of an earlier boot.
    let note = std::fs::read_dir(&notes)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .unwrap();
    std::fs::rename(note, notes.join("an-earlier-boot.json")).unwrap();
    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn a_damaged_record_blocks_downgrade_without_touching_hooks_or_machine_state() {
    let fixture = machine_with_a_record();
    let file = &record_files(&fixture)[0];
    std::fs::write(file, "broken").unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("damaged"), "{stderr}");
    assert!(stderr.contains("Restart this computer"), "{stderr}");
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(std::fs::read(file).unwrap(), b"broken");
    assert_eq!(
        std::fs::read_to_string(fixture.xdg_config.join("brain/migrations/version"))
            .unwrap()
            .trim(),
        env!("CARGO_PKG_VERSION")
    );
}

#[test]
fn direct_downgrade_also_checks_live_guards_even_without_legacy_process_files() {
    use brain::startup_migration::live::LiveGuard;
    let fixture = machine_with_a_record();
    let tui = LiveGuard::register_tui(
        &fixture.home,
        brain::workspace::WorkspaceId::new(),
        "family",
    )
    .unwrap();
    let server = LiveGuard::register_server(&fixture.home).unwrap();
    for guard in [tui, server] {
        let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);
        assert!(!output.status.success());
        assert!(hooks_match(&fixture, "scripts"));
        assert_eq!(record_files(&fixture).len(), 1);
        drop(guard);
    }
    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn downgrade_refuses_a_dangling_claim_even_if_the_owner_join_is_empty() {
    let fixture = machine_with_a_record();
    let file = &record_files(&fixture)[0];
    let record = rusqlite::Connection::open(file).unwrap();
    record
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
         INSERT INTO claims VALUES ('codex','saved-session','missing-launch', 1);",
        )
        .unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("damaged"), "{stderr}");
    assert!(hooks_match(&fixture, "scripts"));
    assert!(file.exists());
}

#[test]
fn a_symlinked_root_is_never_a_downgrade_target() {
    let fixture = machine_with_a_record();
    let outside = fixture.work.with_file_name("outside");
    std::fs::rename(&fixture.work, &outside).unwrap();
    std::os::unix::fs::symlink(outside, &fixture.work).unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    assert!(!output.status.success());
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(record_files(&fixture).len(), 1);
}

#[test]
fn reconciliation_checks_every_root_before_an_earlier_migration_can_replace_an_edit() {
    let fixture = machine_with_a_record();
    let deleted = fixture.family.join(".brain/hooks").join(HOOKS[0]);
    std::fs::remove_file(&deleted).unwrap();
    let edited = fixture.work.join(".brain/hooks").join(HOOKS[1]);
    std::fs::write(&edited, "# my own edit\n").unwrap();

    let output = fixture.run(&["workspace", "list"]);

    assert!(!output.status.success());
    assert!(!deleted.exists(), "no earlier hook writer may run");
    assert_eq!(std::fs::read_to_string(edited).unwrap(), "# my own edit\n");
}

#[test]
fn a_damaged_witness_lock_blocks_downgrade_before_hook_replacement() {
    let fixture = machine_with_a_record();
    let lock = directories(&fixture)[1].join("lock");
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();

    let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

    assert!(!output.status.success());
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(record_files(&fixture).len(), 1);
}

#[test]
fn direct_installer_handoff_cannot_cross_the_epoch_of_an_open_tui() {
    use brain::startup_migration::live::{LiveGuard, LiveKind, LiveRecord};
    let fixture = machine_on_the_last_release();
    let _tui = LiveGuard::register_at(
        &fixture.home,
        &LiveRecord {
            schema_version: 1,
            kind: LiveKind::Tui,
            pid: std::process::id(),
            version: LAST_WITHOUT_OWNERSHIP.into(),
            compat_epoch: 4,
            workspace_id: None,
            workspace_name: Some("family".into()),
        },
    )
    .unwrap();

    let output = fixture.run(&[
        "__migrate",
        "--from-version",
        LAST_WITHOUT_OWNERSHIP,
        "--to-version",
        env!("CARGO_PKG_VERSION"),
    ]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("family"));
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}
