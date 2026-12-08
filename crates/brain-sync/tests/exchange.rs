//! The guarded exchange and the apply journal (plan unit M2.4). Tests wait
//! for conditions, never for time.

mod support;

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

use brain_sync::ledger::{PendingKind, PendingRow};
use brain_sync::testing::{CrashPoint, Crashed, Hooks, MemoryRemote, PathHook, file};
use brain_sync::{StepReport, Value, layout};
use support::replica::{NOW_MS, Replica, T0, workspace};
use support::scenarios::candidates;

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

/// A and B both hold `a.md` as `old`. Then A writes `new` one second later
/// and publishes it.
fn incoming_edit(remote: &MemoryRemote) -> (Replica, Replica) {
    let mut a = replica(remote, "hw-a");
    let mut b = replica(remote, "hw-b");
    a.write("a.md", "old\n", T0);
    a.sync();
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("old\n"));
    a.write("a.md", "new\n", T0 + 1_000);
    a.sync();
    (a, b)
}

fn crash_at(point: CrashPoint) -> Hooks {
    Hooks {
        crash_at: Some(point),
        ..Hooks::default()
    }
}

/// A hook that runs `act` on the first call only.
fn once(act: impl FnOnce(&Path) + Send + 'static) -> PathHook {
    let mut act = Some(act);
    Box::new(move |path: &Path| {
        if let Some(act) = act.take() {
            act(path);
        }
    })
}

/// Writes `content` to `path` with the modification time `mtime_ms`, as an
/// editor's save would.
fn save(path: &Path, content: &str, mtime_ms: i64) {
    fs::write(path, content).expect("save the file");
    let ms = u64::try_from(mtime_ms).expect("a positive mtime");
    File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(ms)))
        .expect("set the mtime");
}

fn assert_crashed(result: anyhow::Result<StepReport>, point: CrashPoint) {
    let error = result.expect_err("the step crashes");
    let crashed = error
        .downcast_ref::<Crashed>()
        .unwrap_or_else(|| panic!("not a test crash: {error:#}"));
    assert_eq!(crashed.0, point);
}

/// The contents of the files in `<staging>/<sub>`.
fn staged(replica: &Replica, sub: &str) -> Vec<String> {
    let dir = replica.dir.path().join("staging").join(sub);
    let mut out: Vec<String> = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .map(|entry| {
                    fs::read_to_string(entry.expect("a staging entry").path())
                        .expect("read a staging file")
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn rows(replica: &Replica) -> Vec<(String, PendingKind)> {
    replica
        .engine
        .pending()
        .expect("read the pending rows")
        .into_iter()
        .map(|PendingRow { path, kind, .. }| (path, kind))
        .collect()
}

fn journal(replica: &Replica) -> usize {
    replica
        .engine
        .ledger()
        .applies()
        .expect("read the apply journal")
        .len()
}

#[test]
fn an_existing_file_is_replaced_and_the_old_bytes_survive_until_commit() {
    let remote = MemoryRemote::new();
    let (_a, mut b) = incoming_edit(&remote);
    b.engine.set_test_hooks(crash_at(CrashPoint::AfterSwap));
    assert_crashed(b.try_sync(), CrashPoint::AfterSwap);
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
    assert_eq!(staged(&b, "install"), vec!["old\n".to_owned()]);

    b.reopen(Box::new(remote));
    assert_eq!(staged(&b, "install").len(), 0);
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
}

#[test]
fn the_installed_file_has_the_recorded_mtime() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    // One blob, two modification times: the staged copy can carry at most
    // one of them.
    a.write("x.md", "x\n", T0 + 1_234);
    a.write("y.md", "x\n", T0 + 5_678);
    a.sync();
    b.sync();
    assert_eq!(b.mtime_ms("x.md"), T0 + 1_234);
    assert_eq!(b.mtime_ms("y.md"), T0 + 5_678);
}

#[test]
fn install_creates_missing_parent_directories() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("deep/er/still/x.md", "x\n", T0);
    a.sync();
    b.sync();
    assert_eq!(b.read("deep/er/still/x.md").as_deref(), Some("x\n"));
}

#[test]
fn a_file_that_appears_before_the_swap_is_not_replaced() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    b.sync();
    a.write("n.md", "remote\n", T0);
    a.sync();
    b.engine.set_test_hooks(Hooks {
        after_revalidate: Some(once(|path| save(path, "local\n", T0 + 5_000))),
        ..Hooks::default()
    });
    b.sync();
    assert_eq!(b.read("n.md").as_deref(), Some("local\n"));
    assert_eq!(candidates(&b, "n.md"), 2);
    assert_eq!(staged(&b, "install").len(), 0);
    a.sync();
    assert_eq!(a.read("n.md").as_deref(), Some("local\n"));
    assert_eq!(candidates(&a, "n.md"), 2);
}

#[test]
fn an_edit_between_revalidation_and_swap_is_captured_not_lost() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = incoming_edit(&remote);
    b.engine.set_test_hooks(Hooks {
        after_revalidate: Some(once(|path| save(path, "edited\n", T0 + 5_000))),
        ..Hooks::default()
    });
    b.sync();
    a.sync();
    b.sync();
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("edited\n"));
        assert_eq!(replica.mtime_ms("a.md"), T0 + 5_000);
        assert_eq!(candidates(replica, "a.md"), 2);
    }
    assert_eq!(staged(&b, "install").len(), 0);
}

#[test]
fn r4_an_editor_save_during_install_keeps_both_versions() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = incoming_edit(&remote);
    // B's save is older than A's change, so A's stays current.
    b.engine.set_test_hooks(Hooks {
        after_revalidate: Some(once(|path| save(path, "saved on b\n", T0 + 500))),
        ..Hooks::default()
    });
    b.sync();
    a.sync();
    b.sync();
    let keys = remote.keys();
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("new\n"));
        let found = replica
            .engine
            .ledger()
            .candidates(&file("a.md"))
            .expect("read the candidates");
        let mut lens: Vec<u64> = found
            .iter()
            .map(|candidate| match &candidate.value {
                Value::Blob { sha256, len } => {
                    assert!(keys.contains(&layout::object(sha256)), "kept remotely");
                    *len
                }
                other => panic!("not a blob: {other:?}"),
            })
            .collect();
        lens.sort_unstable();
        assert_eq!(lens, vec![4, 11], "both versions are candidates");
    }
}

#[test]
fn a_deletion_moves_the_file_aside_and_removes_it_after_commit() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("gone.md", "bye\n", T0);
    a.sync();
    b.sync();
    a.delete("gone.md");
    a.sync();
    b.engine.set_test_hooks(crash_at(CrashPoint::AfterSwap));
    assert_crashed(b.try_sync(), CrashPoint::AfterSwap);
    assert_eq!(b.read("gone.md"), None);
    assert_eq!(staged(&b, "displaced"), vec!["bye\n".to_owned()]);

    b.reopen(Box::new(remote));
    assert_eq!(staged(&b, "displaced").len(), 0);
    assert_eq!(journal(&b), 0);
    assert_eq!(b.sync().captured, 0, "the deletion is not captured again");
    assert_eq!(b.read("gone.md"), None);
    a.sync();
    assert_eq!(a.read("gone.md"), None);
}

#[test]
fn a_crash_before_the_swap_leaves_the_target_untouched() {
    let remote = MemoryRemote::new();
    let (_a, mut b) = incoming_edit(&remote);
    b.engine
        .set_test_hooks(crash_at(CrashPoint::AfterApplyJournal));
    assert_crashed(b.try_sync(), CrashPoint::AfterApplyJournal);
    assert_eq!(b.read("a.md").as_deref(), Some("old\n"));
    assert_eq!(journal(&b), 1);

    b.reopen(Box::new(remote));
    assert_eq!(journal(&b), 0);
    assert_eq!(staged(&b, "install").len(), 0);
    assert_eq!(b.read("a.md").as_deref(), Some("old\n"));
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
    assert_eq!(staged(&b, "install").len(), 0);
}

#[test]
fn a_crash_after_the_swap_finishes_on_reopen() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = incoming_edit(&remote);
    b.engine.set_test_hooks(crash_at(CrashPoint::AfterSwap));
    assert_crashed(b.try_sync(), CrashPoint::AfterSwap);
    assert_eq!(journal(&b), 1);

    b.reopen(Box::new(remote));
    assert_eq!(journal(&b), 0);
    assert_eq!(staged(&b, "install").len(), 0);
    assert_eq!(
        b.sync().captured,
        0,
        "the installed file is not a local edit"
    );
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
    assert_eq!(candidates(&b, "a.md"), 1);
    assert!(rows(&b).is_empty(), "{:?}", rows(&b));
    assert_eq!(a.sync().discovered, 0);
}

#[test]
fn a_crash_after_commit_removes_the_displaced_file() {
    let remote = MemoryRemote::new();
    let (_a, mut b) = incoming_edit(&remote);
    b.engine
        .set_test_hooks(crash_at(CrashPoint::AfterApplyCommit));
    assert_crashed(b.try_sync(), CrashPoint::AfterApplyCommit);
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
    assert_eq!(journal(&b), 0);
    assert_eq!(staged(&b, "install"), vec!["old\n".to_owned()]);

    b.reopen(Box::new(remote));
    assert_eq!(staged(&b, "install").len(), 0);
    assert_eq!(b.sync().captured, 0);
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
}

#[test]
fn a_filesystem_without_exchange_defers_and_never_overwrites() {
    let remote = MemoryRemote::new();
    let (_a, mut b) = incoming_edit(&remote);
    b.engine.set_test_hooks(Hooks {
        swap_unsupported: true,
        ..Hooks::default()
    });
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("old\n"));
    assert_eq!(rows(&b), vec![("a.md".to_owned(), PendingKind::NoExchange)]);
    assert_eq!(staged(&b, "install").len(), 0);
    assert_eq!(journal(&b), 0);

    b.engine.set_test_hooks(Hooks::default());
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("new\n"));
    assert!(rows(&b).is_empty(), "{:?}", rows(&b));
}

#[test]
fn a_failed_install_is_pending_and_earlier_installs_are_reported() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("free/b.md", "old\n", T0);
    a.write("locked/a.md", "old\n", T0);
    a.sync();
    b.sync();
    let locked = b.root().join("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).expect("lock the directory");
    a.write("free/b.md", "new\n", T0 + 1_000);
    a.write("locked/a.md", "new\n", T0 + 1_000);
    a.sync();

    let report = b.sync();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("unlock it");
    assert_eq!(
        report
            .applied
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        vec!["free/b.md".to_owned()]
    );
    assert_eq!(b.read("free/b.md").as_deref(), Some("new\n"));
    assert_eq!(b.read("locked/a.md").as_deref(), Some("old\n"));
    assert_eq!(
        rows(&b),
        vec![("locked/a.md".to_owned(), PendingKind::Unreadable)]
    );
    assert_eq!(staged(&b, "install").len(), 0);
    assert_eq!(journal(&b), 0);

    b.sync();
    assert_eq!(b.read("locked/a.md").as_deref(), Some("new\n"));
    assert!(rows(&b).is_empty(), "{:?}", rows(&b));
}

#[test]
fn a_directory_that_takes_the_files_place_before_the_swap_is_put_back() {
    let remote = MemoryRemote::new();
    let (_a, mut b) = incoming_edit(&remote);
    b.engine.set_test_hooks(Hooks {
        after_revalidate: Some(once(|path| {
            fs::remove_file(path).expect("remove the file");
            fs::create_dir(path).expect("put a directory there");
            fs::write(path.join("inner.md"), "inner\n").expect("fill it");
        })),
        ..Hooks::default()
    });
    b.sync();
    assert_eq!(b.read("a.md/inner.md").as_deref(), Some("inner\n"));
    assert_eq!(staged(&b, "install").len(), 0);
    assert_eq!(journal(&b), 0);
}

/// Replaces `path` the way an editor's atomic save does: a new file renamed
/// over it.
fn atomic_save(path: &Path, content: &str, mtime_ms: i64) {
    let temp = path.with_extension("saving");
    save(&temp, content, mtime_ms);
    fs::rename(&temp, path).expect("rename the save into place");
}

#[test]
fn a_swap_left_unsettled_in_process_does_not_revert_the_install() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = incoming_edit(&remote);
    b.engine.set_test_hooks(crash_at(CrashPoint::AfterSwap));
    assert_crashed(b.try_sync(), CrashPoint::AfterSwap);
    // No reopen: the next step's capture sees the installed file first.
    b.sync();
    a.sync();
    b.sync();
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("new\n"));
        assert_eq!(candidates(replica, "a.md"), 1);
    }
    assert_eq!(journal(&b), 0);
}

#[test]
fn a_save_after_an_unsettled_swap_is_kept() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = incoming_edit(&remote);
    b.engine.set_test_hooks(crash_at(CrashPoint::AfterSwap));
    assert_crashed(b.try_sync(), CrashPoint::AfterSwap);
    atomic_save(&b.root().join("a.md"), "saved after\n", T0 + 5_000);
    b.sync();
    a.sync();
    b.sync();
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("saved after\n"));
        // Recovery settles the install before capture, so the save observes
        // it: no conflict between the two.
        assert_eq!(candidates(replica, "a.md"), 1);
    }
    assert_eq!(journal(&b), 0);
}

#[test]
fn a_recovery_that_fails_once_judges_the_displaced_file_by_its_journaled_fingerprint() {
    let remote = MemoryRemote::new();
    let (mut a, mut b) = incoming_edit(&remote);
    b.engine.set_test_hooks(crash_at(CrashPoint::AfterSwap));
    assert_crashed(b.try_sync(), CrashPoint::AfterSwap);
    // Recovery cannot look into the install directory, so capture sees the
    // installed file first and adopts it.
    let install = b.dir.path().join("staging").join("install");
    fs::set_permissions(&install, fs::Permissions::from_mode(0o000)).expect("lock install/");
    b.sync();
    fs::set_permissions(&install, fs::Permissions::from_mode(0o755)).expect("unlock install/");
    assert_eq!(journal(&b), 1);
    b.sync();
    a.sync();
    b.sync();
    for replica in [&a, &b] {
        assert_eq!(replica.read("a.md").as_deref(), Some("new\n"));
        assert_eq!(candidates(replica, "a.md"), 1);
    }
    assert_eq!(journal(&b), 0);
    assert_eq!(staged(&b, "install").len(), 0);
}

#[test]
fn a_save_moved_aside_by_an_interrupted_deletion_wins_after_reopen() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("gone.md", "bye\n", T0);
    a.sync();
    b.sync();
    a.delete("gone.md");
    a.sync();
    // The save is newer than A's deletion, which is stamped at A's `now`.
    b.clock.advance(60_000);
    b.engine.set_test_hooks(Hooks {
        crash_at: Some(CrashPoint::AfterSwap),
        after_revalidate: Some(once(|path| atomic_save(path, "kept\n", NOW_MS + 10_000))),
        ..Hooks::default()
    });
    assert_crashed(b.try_sync(), CrashPoint::AfterSwap);
    assert_eq!(b.read("gone.md"), None);

    b.reopen(Box::new(remote));
    b.sync();
    a.sync();
    b.sync();
    for replica in [&a, &b] {
        assert_eq!(replica.read("gone.md").as_deref(), Some("kept\n"));
    }
    assert_eq!(staged(&b, "displaced").len(), 0);
}
