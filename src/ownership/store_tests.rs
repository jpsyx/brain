use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::Path;

use super::model::{
    AgentProcess, LaunchRow, LaunchState, NativeConversation, SessionRole, TuiId, TuiRow,
};
use super::schema::{Record, RecordError, ownership_dir, record_path, remove_earlier_boots};
use super::store::{ClaimOutcome, Expected};
use super::witness::{Writer, witness_dir, witness_path};
use crate::agent::AgentKind;

const BOOT: &str = "00000000-0000-0000-0000-00000000b007";

fn tui(workspace: &str) -> TuiRow {
    TuiRow {
        tui_id: TuiId::new(),
        workspace_id: format!("{workspace}-id"),
        workspace_name: workspace.to_owned(),
        brain_version: "0.0.0".to_owned(),
        process: AgentProcess {
            pid: 4242,
            started: Some("then".to_owned()),
        },
        live_lock: format!("{workspace}.lock"),
        started_at: 1,
        superseded: false,
    }
}

fn launch(tui: &TuiRow, nonce: &str) -> LaunchRow {
    LaunchRow {
        launch_nonce: nonce.to_owned(),
        tui_id: tui.tui_id,
        workspace_id: tui.workspace_id.clone(),
        instance_id: Some(format!("{nonce}-tab")),
        tab_title: "Main".to_owned(),
        role: SessionRole::Main,
        frontend: AgentKind::Claude,
        native_id: None,
        state: LaunchState::Claimed,
        agent: None,
        revision: 1,
    }
}

fn conversation(id: &str) -> NativeConversation {
    NativeConversation {
        frontend: AgentKind::Claude,
        native_id: id.to_owned(),
    }
}

fn open(home: &Path) -> Record {
    Record::open(home, BOOT).unwrap()
}

#[test]
fn the_record_is_private_and_reopens_unchanged() {
    let home = tempfile::tempdir().unwrap();
    let mine = tui("brain");
    let record = open(home.path());
    record.insert_tui(&mine).unwrap();
    // Re-inserting the same TUI changes nothing.
    record.insert_tui(&mine).unwrap();
    let path = record_path(home.path(), BOOT);
    let note = witness_path(home.path(), BOOT);
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    assert_eq!(mode(&note), 0o600);
    assert_eq!(mode(&note.parent().unwrap().join("lock")), 0o600);
    assert_eq!(mode(note.parent().unwrap()), 0o700);
    assert_eq!(open(home.path()).contents().unwrap().tuis.len(), 1);
}

#[test]
fn unsafe_and_newer_records_are_damaged() {
    let home = tempfile::tempdir().unwrap();
    let path = record_path(home.path(), BOOT);
    drop(open(home.path()));

    rusqlite::Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 2)
        .unwrap();
    assert!(matches!(
        Record::open(home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));

    std::fs::write(&path, b"not a database, and long enough to be read as one").unwrap();
    assert!(matches!(
        Record::open(home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        Record::open(home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));

    // A missing meta table or loose/unsearchable directory permissions are also damaged, not busy.
    let loose_dir_home = tempfile::tempdir().unwrap();
    drop(open(loose_dir_home.path()));
    let loose_dir = ownership_dir(loose_dir_home.path());
    std::fs::set_permissions(&loose_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        Record::open(loose_dir_home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));
    std::fs::set_permissions(&loose_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let unsearchable = Record::open(loose_dir_home.path(), BOOT);
    std::fs::set_permissions(&loose_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(unsearchable, Err(RecordError::Damaged(_))));

    let broken_schema_home = tempfile::tempdir().unwrap();
    drop(open(broken_schema_home.path()));
    rusqlite::Connection::open(record_path(broken_schema_home.path(), BOOT))
        .unwrap()
        .execute("DROP TABLE meta", [])
        .unwrap();
    assert!(matches!(
        Record::open(broken_schema_home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));
}

#[test]
fn non_directory_ownership_dir_is_damaged() {
    // When no witness note exists, a regular file at ownership_dir is Damaged, not Unavailable.
    let file_dir_home = tempfile::tempdir().unwrap();
    let dir = ownership_dir(file_dir_home.path());
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::fs::write(&dir, b"not a directory").unwrap();
    assert!(matches!(
        Record::open_read_only(file_dir_home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));
    assert!(matches!(
        Record::open(file_dir_home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));

    // A symlink at ownership_dir (whether dangling or pointing at a real dir) is also Damaged.
    for target_exists in [false, true] {
        let symlink_dir_home = tempfile::tempdir().unwrap();
        let dir = ownership_dir(symlink_dir_home.path());
        std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
        let target = dir.with_extension("real");
        if target_exists {
            std::fs::create_dir_all(&target).unwrap();
        }
        symlink(&target, &dir).unwrap();
        assert!(matches!(
            Record::open_read_only(symlink_dir_home.path(), BOOT),
            Err(RecordError::Damaged(_))
        ));
        assert!(matches!(
            Record::open(symlink_dir_home.path(), BOOT),
            Err(RecordError::Damaged(_))
        ));
    }

    // Even when recovering from an Unfinished witness note, a regular file at ownership_dir is Damaged.
    let unfinished_home = tempfile::tempdir().unwrap();
    Writer::lock(unfinished_home.path())
        .unwrap()
        .write(BOOT, None)
        .unwrap();
    let dir = ownership_dir(unfinished_home.path());
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::fs::write(&dir, b"not a directory").unwrap();
    assert!(matches!(
        Record::open(unfinished_home.path(), BOOT),
        Err(RecordError::Damaged(_))
    ));
}

#[test]
fn reading_creates_nothing() {
    let home = tempfile::tempdir().unwrap();
    assert!(Record::open_read_only(home.path(), BOOT).unwrap().is_none());
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn a_new_boot_starts_empty() {
    let home = tempfile::tempdir().unwrap();
    remove_earlier_boots(home.path(), BOOT).unwrap();
    let earlier = "11111111-1111-1111-1111-111111111111";
    drop(Record::open(home.path(), earlier).unwrap());
    open(home.path()).insert_tui(&tui("brain")).unwrap();
    // Where the guards of each boot keep their locks.
    let guards =
        [earlier, BOOT].map(|boot| ownership_dir(home.path()).join(format!("{boot}.guards")));
    for directory in &guards {
        std::fs::create_dir(directory).unwrap();
        std::fs::write(directory.join("one.lock"), "").unwrap();
    }
    remove_earlier_boots(home.path(), BOOT).unwrap();
    assert!(!record_path(home.path(), earlier).exists());
    assert!(!witness_path(home.path(), earlier).exists());
    assert!(!guards[0].exists() && guards[1].join("one.lock").exists());
    assert_eq!(open(home.path()).contents().unwrap().tuis.len(), 1);
}

#[test]
fn remove_earlier_boots_refuses_symlinked_or_non_directory_roots() {
    let earlier = "11111111-1111-1111-1111-111111111111";

    for replace_witness in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let victim = tempfile::tempdir().unwrap();
        let victim_file = victim.path().join(format!("{earlier}.db"));
        let victim_subdir = victim.path().join(format!("{earlier}.guards"));
        let victim_nested = victim_subdir.join("keep.lock");
        std::fs::write(&victim_file, b"keep").unwrap();
        std::fs::create_dir(&victim_subdir).unwrap();
        std::fs::write(&victim_nested, b"keep").unwrap();

        let target_dir = if replace_witness {
            witness_dir(home.path())
        } else {
            ownership_dir(home.path())
        };
        std::fs::create_dir_all(target_dir.parent().unwrap()).unwrap();
        symlink(victim.path(), &target_dir).unwrap();

        let error = remove_earlier_boots(home.path(), BOOT).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(victim_file.exists(), "symlink target file must stay intact");
        assert!(
            victim_nested.exists(),
            "symlink target subdirectory must stay intact"
        );
    }

    for replace_witness in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let target_dir = if replace_witness {
            witness_dir(home.path())
        } else {
            ownership_dir(home.path())
        };
        std::fs::create_dir_all(target_dir.parent().unwrap()).unwrap();
        symlink(home.path().join("missing-target"), &target_dir).unwrap();

        let error = remove_earlier_boots(home.path(), BOOT).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    for replace_witness in [false, true] {
        let file_home = tempfile::tempdir().unwrap();
        let dir = if replace_witness {
            witness_dir(file_home.path())
        } else {
            ownership_dir(file_home.path())
        };
        std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
        std::fs::write(&dir, b"not a directory").unwrap();
        let error = remove_earlier_boots(file_home.path(), BOOT).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    // A symlinked child inside a valid ownership directory is unlinked without touching its target.
    let child_link_home = tempfile::tempdir().unwrap();
    drop(open(child_link_home.path()));
    let external = tempfile::tempdir().unwrap();
    let keep = external.path().join("keep.txt");
    std::fs::write(&keep, b"keep").unwrap();
    let linked_child = ownership_dir(child_link_home.path()).join(format!("{earlier}.guards"));
    symlink(external.path(), &linked_child).unwrap();
    remove_earlier_boots(child_link_home.path(), BOOT).unwrap();
    assert!(std::fs::symlink_metadata(&linked_child).is_err());
    assert!(keep.exists());
}

#[test]
fn contents_returns_an_atomic_snapshot_for_read_write_and_read_only_connections() {
    fn assert_consistent(snapshot: &super::store::Contents) {
        let tuis_by_id: std::collections::HashMap<_, _> =
            snapshot.tuis.iter().map(|row| (row.tui_id, row)).collect();
        for owner in &snapshot.owners {
            let matching = tuis_by_id.get(&owner.tui.tui_id).unwrap_or_else(|| {
                panic!(
                    "owner {} references TUI {} missing from contents.tuis",
                    owner.launch.launch_nonce, owner.tui.tui_id
                )
            });
            assert_eq!(
                **matching, owner.tui,
                "torn snapshot: tuis and owners disagree on TUI {}",
                owner.tui.tui_id
            );
        }
    }

    let home = tempfile::tempdir().unwrap();
    let mut writer = open(home.path());
    let first = tui("brain");
    writer.insert_tui(&first).unwrap();
    writer
        .claim(
            &launch(&first, "l0"),
            Some(&conversation("c0")),
            Expected::Free,
        )
        .unwrap();

    // Direct read-write and read-only consistency check.
    let writable_snapshot = writer.contents().unwrap();
    let read_only = Record::open_read_only(home.path(), BOOT).unwrap().unwrap();
    let read_only_snapshot = read_only.contents().unwrap();
    assert_eq!(writable_snapshot, read_only_snapshot);
    assert!(writer.conn.is_autocommit());
    assert!(read_only.conn.is_autocommit());

    // Concurrent TUI restarts (same pid + process_started) and claims must never produce a torn
    // snapshot where `owners` disagrees with `tuis` on `superseded` or references a missing TUI.
    let done = std::sync::atomic::AtomicBool::new(false);
    let barrier = std::sync::Barrier::new(3);
    std::thread::scope(|scope| {
        let writable_reader = scope.spawn(|| {
            let reader = open(home.path());
            barrier.wait();
            let mut count = 0usize;
            while !done.load(std::sync::atomic::Ordering::Acquire) || count < 5 {
                let snapshot = reader.contents().unwrap();
                assert_consistent(&snapshot);
                assert!(reader.conn.is_autocommit());
                count += 1;
            }
        });

        let read_only_reader = scope.spawn(|| {
            let reader = Record::open_read_only(home.path(), BOOT).unwrap().unwrap();
            barrier.wait();
            let mut count = 0usize;
            while !done.load(std::sync::atomic::Ordering::Acquire) || count < 5 {
                let snapshot = reader.contents().unwrap();
                assert_consistent(&snapshot);
                assert!(reader.conn.is_autocommit());
                count += 1;
            }
        });

        barrier.wait();
        for index in 1..=200 {
            let next = tui("brain");
            writer.insert_tui(&next).unwrap();
            writer
                .claim(
                    &launch(&next, &format!("l{index}")),
                    Some(&conversation(&format!("c{index}"))),
                    Expected::Free,
                )
                .unwrap();
        }
        done.store(true, std::sync::atomic::Ordering::Release);

        writable_reader.join().unwrap();
        read_only_reader.join().unwrap();
    });

    let final_writable = writer.contents().unwrap();
    let final_read_only = read_only.contents().unwrap();
    assert_eq!(final_writable, final_read_only);
    assert_eq!(final_writable.tuis.len(), 201);
    assert_eq!(final_writable.owners.len(), 201);
    assert!(final_writable.tuis[..200].iter().all(|row| row.superseded));
    assert!(!final_writable.tuis[200].superseded);
}

#[test]
fn schema_and_value_corruption_are_damaged_not_unavailable() {
    let wanted = conversation("one");

    // Unknown ownership enum value in launches -> FromSqlConversionFailure -> Damaged.
    let bad_value_home = tempfile::tempdir().unwrap();
    let mut record = open(bad_value_home.path());
    let mine = tui("brain");
    record.insert_tui(&mine).unwrap();
    record
        .claim(&launch(&mine, "one"), Some(&wanted), Expected::Free)
        .unwrap();
    rusqlite::Connection::open(record_path(bad_value_home.path(), BOOT))
        .unwrap()
        .execute("UPDATE launches SET frontend = 'unknown'", [])
        .unwrap();
    assert!(matches!(record.contents(), Err(RecordError::Damaged(_))));
    assert!(record.conn.is_autocommit());
    assert!(matches!(record.launch("one"), Err(RecordError::Damaged(_))));
    assert!(matches!(
        record.owner_of(&wanted),
        Err(RecordError::Damaged(_))
    ));
    let read_only = Record::open_read_only(bad_value_home.path(), BOOT)
        .unwrap()
        .unwrap();
    assert!(matches!(read_only.contents(), Err(RecordError::Damaged(_))));
    assert!(read_only.conn.is_autocommit());

    // Wrong column type in tuis -> InvalidColumnType -> Damaged.
    let bad_type_home = tempfile::tempdir().unwrap();
    let record = open(bad_type_home.path());
    record.insert_tui(&tui("brain")).unwrap();
    rusqlite::Connection::open(record_path(bad_type_home.path(), BOOT))
        .unwrap()
        .execute("UPDATE tuis SET pid = 'not-a-pid'", [])
        .unwrap();
    assert!(matches!(record.contents(), Err(RecordError::Damaged(_))));
    assert!(record.conn.is_autocommit());

    // Out-of-range integer in tuis -> IntegralValueOutOfRange -> Damaged.
    let bad_range_home = tempfile::tempdir().unwrap();
    let record = open(bad_range_home.path());
    record.insert_tui(&tui("brain")).unwrap();
    rusqlite::Connection::open(record_path(bad_range_home.path(), BOOT))
        .unwrap()
        .execute("UPDATE tuis SET pid = 999999999999", [])
        .unwrap();
    assert!(matches!(record.contents(), Err(RecordError::Damaged(_))));
    assert!(record.conn.is_autocommit());

    // Missing table outside meta -> SQLITE_ERROR (ErrorCode::Unknown) -> Damaged.
    let missing_table_home = tempfile::tempdir().unwrap();
    let record = open(missing_table_home.path());
    rusqlite::Connection::open(record_path(missing_table_home.path(), BOOT))
        .unwrap()
        .execute_batch("DROP TABLE claims; DROP TABLE launches;")
        .unwrap();
    assert!(matches!(record.contents(), Err(RecordError::Damaged(_))));
    assert!(record.conn.is_autocommit());
    assert!(matches!(
        record.owner_of(&wanted),
        Err(RecordError::Damaged(_))
    ));

    // Transient busy errors still map to Unavailable.
    let busy = rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error {
            code: rusqlite::ErrorCode::DatabaseBusy,
            extended_code: rusqlite::ffi::SQLITE_BUSY,
        },
        None,
    );
    assert!(matches!(
        RecordError::from(busy),
        RecordError::Unavailable(_)
    ));
}

#[test]
fn a_second_claim_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mut record = open(home.path());
    let (first, second) = (tui("brain"), tui("family"));
    record.insert_tui(&first).unwrap();
    record.insert_tui(&second).unwrap();
    let wanted = conversation("shared");
    let claim = |record: &mut Record, launch: &LaunchRow| {
        record.claim(launch, Some(&wanted), Expected::Free).unwrap()
    };
    assert_eq!(
        claim(&mut record, &launch(&first, "one")),
        ClaimOutcome::Granted
    );
    assert_eq!(
        claim(&mut record, &launch(&second, "two")),
        ClaimOutcome::Changed
    );
    assert!(record.launch("two").unwrap().is_none());
    assert_eq!(
        record
            .owner_of(&wanted)
            .unwrap()
            .unwrap()
            .launch
            .launch_nonce,
        "one"
    );
}

#[test]
fn stale_writers_change_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mut record = open(home.path());
    let (mine, other) = (tui("brain"), tui("family"));
    record.insert_tui(&mine).unwrap();
    record.insert_tui(&other).unwrap();
    let wanted = conversation("one");
    record
        .claim(&launch(&mine, "new"), Some(&wanted), Expected::Free)
        .unwrap();
    let seen = record.owner_of(&wanted).unwrap().unwrap();
    assert!(
        record
            .advance(mine.tui_id, "new", LaunchState::Spawning)
            .unwrap()
    );
    let before = record.contents().unwrap();

    // An old launch, another TUI, and a decision from before the last change.
    assert!(
        !record
            .advance(mine.tui_id, "old", LaunchState::Running)
            .unwrap()
    );
    assert!(!record.release(mine.tui_id, "old").unwrap());
    assert!(!record.release(other.tui_id, "new").unwrap());
    assert!(!record.clear("new", seen.launch.revision).unwrap());
    assert_eq!(
        record.add_claim(&conversation("other"), "old").unwrap(),
        ClaimOutcome::Changed
    );
    let late = record.claim(
        &launch(&other, "late"),
        Some(&wanted),
        Expected::Replace(&seen),
    );
    assert_eq!(late.unwrap(), ClaimOutcome::Changed);
    assert_eq!(record.contents().unwrap(), before);
}

#[test]
fn a_finished_rotation_frees_only_the_previous_conversation() {
    let home = tempfile::tempdir().unwrap();
    let mut record = open(home.path());
    let mine = tui("brain");
    record.insert_tui(&mine).unwrap();
    let (old, new, nested) = (
        conversation("old"),
        conversation("new"),
        conversation("nested"),
    );
    record
        .claim(&launch(&mine, "one"), Some(&old), Expected::Free)
        .unwrap();
    assert!(
        !record.settle_rotation("one", &new).unwrap(),
        "new is not claimed yet"
    );
    record.add_claim(&new, "one").unwrap();
    record.add_claim(&nested, "one").unwrap();
    assert!(record.settle_rotation("one", &new).unwrap());
    assert!(record.owner_of(&old).unwrap().is_none());
    assert_eq!(
        record
            .owner_of(&new)
            .unwrap()
            .unwrap()
            .launch
            .native_id
            .as_deref(),
        Some("new")
    );
    assert!(record.owner_of(&nested).unwrap().is_some());
}

#[test]
fn a_restarted_tui_supersedes_the_one_before_it() {
    let home = tempfile::tempdir().unwrap();
    let record = open(home.path());
    record.insert_tui(&tui("brain")).unwrap();
    record.insert_tui(&tui("brain")).unwrap();
    let tuis = record.contents().unwrap().tuis;
    assert_eq!(
        tuis.iter().map(|tui| tui.superseded).collect::<Vec<_>>(),
        [true, false]
    );

    // Without a recorded start time, a later TUI with the same PID does not supersede the older one.
    let no_start_home = tempfile::tempdir().unwrap();
    let no_start_record = open(no_start_home.path());
    let mut first = tui("brain");
    first.process.started = None;
    let mut second = tui("brain");
    second.process.started = None;
    no_start_record.insert_tui(&first).unwrap();
    no_start_record.insert_tui(&second).unwrap();
    let tuis = no_start_record.contents().unwrap().tuis;
    assert_eq!(
        tuis.iter().map(|tui| tui.superseded).collect::<Vec<_>>(),
        [false, false]
    );
}

#[test]
fn replace_clear_release_rename_and_idle_tui_cleanup_work_for_exact_owners() {
    let home = tempfile::tempdir().unwrap();
    let mut record = open(home.path());
    let (first, second) = (tui("brain"), tui("family"));
    record.insert_tui(&first).unwrap();
    record.insert_tui(&second).unwrap();
    let wanted = conversation("shared");

    assert_eq!(
        record
            .claim(&launch(&first, "one"), Some(&wanted), Expected::Free)
            .unwrap(),
        ClaimOutcome::Granted
    );
    assert!(!record.remove_idle_tui(first.tui_id).unwrap());
    assert_eq!(record.instance_owners("one-tab").unwrap().len(), 1);

    // Only the owning TUI can rename a tab.
    record.rename(second.tui_id, "one-tab", "Hijack").unwrap();
    assert_eq!(
        record.launch("one").unwrap().unwrap().launch.tab_title,
        "Main"
    );
    record.rename(first.tui_id, "one-tab", "Renamed").unwrap();
    let current = record.owner_of(&wanted).unwrap().unwrap();
    assert_eq!(current.launch.tab_title, "Renamed");

    // Replacing with the current revision atomically transfers the claim.
    assert_eq!(
        record
            .claim(
                &launch(&second, "two"),
                Some(&wanted),
                Expected::Replace(&current),
            )
            .unwrap(),
        ClaimOutcome::Granted
    );
    assert!(record.launch("one").unwrap().is_none());
    assert!(record.remove_idle_tui(first.tui_id).unwrap());
    assert!(!record.remove_idle_tui(first.tui_id).unwrap());

    // Exact clear and release delete both the launch and its claims.
    let second_owner = record.owner_of(&wanted).unwrap().unwrap();
    assert!(record.clear("two", second_owner.launch.revision).unwrap());
    assert!(record.owner_of(&wanted).unwrap().is_none());

    assert_eq!(
        record
            .claim(&launch(&second, "three"), Some(&wanted), Expected::Free)
            .unwrap(),
        ClaimOutcome::Granted
    );
    assert!(record.release(second.tui_id, "three").unwrap());
    assert!(record.owner_of(&wanted).unwrap().is_none());
    assert!(record.remove_idle_tui(second.tui_id).unwrap());
    assert!(record.contents().unwrap().tuis.is_empty());
}

#[test]
fn a_late_start_time_cannot_revive_a_closed_main() {
    let home = tempfile::tempdir().unwrap();
    let mut record = open(home.path());
    let mine = tui("brain");
    record.insert_tui(&mine).unwrap();
    record
        .claim(&launch(&mine, "one"), None, Expected::Free)
        .unwrap();
    record
        .advance(mine.tui_id, "one", LaunchState::Spawning)
        .unwrap();
    assert!(record.record_agent(mine.tui_id, "one", 77).unwrap());
    record
        .advance(mine.tui_id, "one", LaunchState::Reserved)
        .unwrap();
    record
        .record_start_time(mine.tui_id, "one", 77, "then")
        .unwrap();
    let launch = record.launch("one").unwrap().unwrap().launch;
    assert_eq!((launch.state, launch.agent), (LaunchState::Reserved, None));
}
