//! Stat-gated capture, the capture policy and per-path problems (plan unit
//! M2.1). Tests wait for conditions, never for time.

mod support;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use brain_sync::ledger::{PendingKind, PendingRow};
use brain_sync::testing::{Hooks, MemoryRemote};
use brain_sync::{Capture, EngineConfig, RelPath, Work};
use support::replica::{LIVENESS, Replica, T0, workspace};

fn replica(remote: &MemoryRemote, hardware: &str) -> Replica {
    Replica::new(Box::new(remote.clone()), workspace(1), hardware)
}

fn configured(
    remote: &MemoryRemote,
    hardware: &str,
    edit: impl FnOnce(&mut EngineConfig),
) -> Replica {
    Replica::with_config(Box::new(remote.clone()), workspace(1), hardware, edit)
}

fn excludes(config: &mut EngineConfig) {
    config.excludes = vec!["drafts/**".to_owned(), "*.tmp".to_owned()];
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

fn names(replica: &Replica) -> Vec<String> {
    replica.tree().into_keys().collect()
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set a file mode");
}

fn capture_only(capture: Capture) -> Work {
    Work {
        capture,
        publish: false,
        discover: false,
        materialize: false,
        confirm_deletes: false,
    }
}

#[test]
fn an_unchanged_tree_is_scanned_without_reading_a_file() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    for n in 0..500 {
        a.write(&format!("dir{}/note{n}.md", n % 10), &format!("{n}\n"), T0);
    }
    let first = a.sync();
    assert_eq!(first.hashed, 500);

    let second = a.sync();
    assert_eq!(second.hashed, 0);
    assert_eq!(second.captured, 0);
}

#[test]
fn a_hint_for_an_unchanged_path_reads_nothing() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("notes/a.md", "one\n", T0);
    a.sync();

    a.engine
        .hint(&[RelPath::new("notes/a.md").unwrap()])
        .unwrap();
    let report = a
        .engine
        .run_until_settled(&capture_only(Capture::Hints), LIVENESS)
        .unwrap();
    assert_eq!(report.hashed, 0);
    assert_eq!(report.captured, 0);
}

#[test]
fn one_changed_file_among_many_hashes_one_file() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    for n in 0..50 {
        a.write(&format!("note{n}.md"), &format!("{n}\n"), T0);
    }
    a.sync();
    a.write("note7.md", "seven, edited\n", T0 + 1_000);
    let report = a.sync();
    assert_eq!(report.hashed, 1);
    assert_eq!(report.captured, 1);
}

#[test]
fn an_unreadable_file_becomes_pending_and_the_rest_syncs() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "a\n", T0);
    a.write("b.md", "b\n", T0);
    a.write("secret.md", "secret\n", T0);
    let secret = a.root().join("secret.md");
    set_mode(&secret, 0o000);
    a.sync();
    assert_eq!(
        rows(&a),
        vec![("secret.md".to_owned(), PendingKind::Unreadable)]
    );

    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(names(&b), ["a.md", "b.md"]);

    set_mode(&secret, 0o644);
    a.sync();
    assert!(rows(&a).is_empty(), "{:?}", rows(&a));
    b.sync();
    assert_eq!(b.read("secret.md").as_deref(), Some("secret\n"));
}

#[test]
fn a_symlink_is_pending_and_never_followed() {
    let remote = MemoryRemote::new();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("x.md"), "outside\n").unwrap();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "a\n", T0);
    symlink(outside.path(), a.root().join("link")).unwrap();
    a.sync();
    a.engine
        .hint(&[RelPath::new("link/x.md").unwrap()])
        .unwrap();
    a.sync();
    assert_eq!(
        rows(&a),
        vec![("link".to_owned(), PendingKind::Unsupported)]
    );

    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(names(&b), ["a.md"]);
}

#[test]
fn a_file_that_changes_during_capture_is_retried() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.sync();
    a.write("a.md", "first\n", T0);
    let mut fired = false;
    a.engine.set_test_hooks(Hooks {
        after_clone: Some(Box::new(move |path: &Path| {
            if !fired {
                fired = true;
                fs::write(path, "second, longer\n").expect("rewrite during capture");
            }
        })),
        ..Hooks::default()
    });

    let first = a.engine.step(&capture_only(Capture::Reconcile)).unwrap();
    assert_eq!(first.captured, 0);
    assert_eq!(first.hashed, 1);
    assert!(!first.settled, "the changing path is hinted again");
    assert_eq!(rows(&a), vec![("a.md".to_owned(), PendingKind::Changing)]);

    let second = a.engine.step(&capture_only(Capture::Hints)).unwrap();
    assert_eq!(second.captured, 1);
    assert!(second.settled);
    assert_eq!(rows(&a).len(), 0);

    a.sync();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("second, longer\n"));
}

#[test]
fn excluded_paths_are_never_captured_or_installed() {
    let remote = MemoryRemote::new();
    let mut a = configured(&remote, "hw-a", excludes);
    let mut b = configured(&remote, "hw-b", excludes);
    let mut c = replica(&remote, "hw-c");
    a.write("keep.md", "keep\n", T0);
    a.write("drafts/a.md", "draft\n", T0);
    a.write("x.tmp", "tmp\n", T0);
    a.write("deep/y.tmp", "tmp\n", T0);
    b.write("drafts/local.md", "mine\n", T0);
    c.write("drafts/c.md", "from c\n", T0);
    c.write("c.tmp", "from c\n", T0);
    for _ in 0..2 {
        a.sync();
        b.sync();
        c.sync();
    }
    assert_eq!(names(&a), ["deep/y.tmp", "drafts/a.md", "keep.md", "x.tmp"]);
    assert_eq!(names(&b), ["drafts/local.md", "keep.md"]);
    assert_eq!(b.read("drafts/local.md").as_deref(), Some("mine\n"));
    assert_eq!(names(&c), ["c.tmp", "drafts/c.md", "keep.md"]);
}

#[test]
fn a_path_that_becomes_excluded_is_not_a_deletion() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("notes/a.md", "a\n", T0);
    a.write("other.md", "other\n", T0);
    a.sync();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(names(&b), ["notes/a.md", "other.md"]);

    a.reopen_with(Box::new(remote), |config| {
        config.excludes = vec!["notes/**".to_owned()];
    });
    a.delete("notes/a.md");
    let report = a.sync();
    assert_eq!(report.captured, 0);
    b.sync();
    assert_eq!(names(&b), ["notes/a.md", "other.md"]);
}

#[test]
fn a_file_over_max_size_is_skipped_in_both_directions() {
    let remote = MemoryRemote::new();
    let mut a = configured(&remote, "hw-a", |config| config.max_size = Some(100));
    let mut b = replica(&remote, "hw-b");
    let big = "x".repeat(200);
    a.write("big.bin", &big, T0);
    a.write("same.bin", &big, T0);
    a.write("small.md", "small\n", T0);
    a.sync();
    b.write("big2.bin", &big, T0);
    b.write("same.bin", "small on b\n", T0);
    b.sync();
    a.sync();
    b.sync();
    assert_eq!(names(&b), ["big2.bin", "same.bin", "small.md"]);
    assert_eq!(b.read("same.bin").as_deref(), Some("small on b\n"));
    assert_eq!(names(&a), ["big.bin", "same.bin", "small.md"]);
    assert_eq!(a.read("same.bin").as_deref(), Some(big.as_str()));
}

#[test]
fn the_staging_directory_inside_the_root_is_never_captured() {
    let remote = MemoryRemote::new();
    let mut a = configured(&remote, "hw-a", |config| {
        config.staging_dir = config.root.join(".brain-sync-staging");
    });
    a.write("a.md", "a\n", T0);
    let first = a.sync();
    assert_eq!(first.hashed, 1);
    let second = a.sync();
    assert_eq!(second.hashed, 0);
    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(names(&b), ["a.md"]);
}

#[test]
fn an_unreadable_directory_is_pending_and_nothing_under_it_is_deleted() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("a.md", "a\n", T0);
    a.write("locked/f.md", "f\n", T0);
    a.sync();
    let locked = a.root().join("locked");
    set_mode(&locked, 0o000);
    a.write("b.md", "b\n", T0);
    a.sync();
    let pending = rows(&a);
    set_mode(&locked, 0o755);
    assert!(
        pending.contains(&("locked".to_owned(), PendingKind::Unreadable)),
        "{pending:?}"
    );

    let mut b = replica(&remote, "hw-b");
    b.sync();
    assert_eq!(names(&b), ["a.md", "b.md", "locked/f.md"]);
    a.sync();
    assert!(rows(&a).is_empty(), "{:?}", rows(&a));
}

#[test]
fn a_directory_at_a_winner_path_is_pending_and_the_rest_installs() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("x", "a file on a\n", T0);
    a.write("y.md", "y\n", T0);
    a.sync();
    let mut b = replica(&remote, "hw-b");
    b.write("x/inner.md", "inner\n", T0);
    b.sync();
    assert_eq!(b.read("y.md").as_deref(), Some("y\n"));
    assert_eq!(b.read("x/inner.md").as_deref(), Some("inner\n"));
    assert_eq!(rows(&b), vec![("x".to_owned(), PendingKind::Unsupported)]);

    a.sync();
    assert_eq!(a.read("x").as_deref(), Some("a file on a\n"));
    assert_eq!(
        rows(&a),
        vec![("x/inner.md".to_owned(), PendingKind::Unsupported)]
    );
}

#[test]
fn a_symlink_at_a_winner_path_is_pending_and_the_rest_installs() {
    let remote = MemoryRemote::new();
    let outside = tempfile::tempdir().unwrap();
    let mut a = replica(&remote, "hw-a");
    a.write("x.md", "x\n", T0);
    a.write("y.md", "y\n", T0);
    a.sync();
    let mut b = replica(&remote, "hw-b");
    symlink(outside.path(), b.root().join("x.md")).unwrap();
    b.sync();
    assert_eq!(b.read("y.md").as_deref(), Some("y\n"));
    assert!(
        fs::symlink_metadata(b.root().join("x.md"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        rows(&b),
        vec![("x.md".to_owned(), PendingKind::Unsupported)]
    );
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn a_path_that_stops_being_skipped_is_installed() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.write("drafts/x.md", "x\n", T0);
    a.write("big.bin", &"x".repeat(200), T0);
    a.sync();
    let mut b = configured(&remote, "hw-b", |config| {
        excludes(config);
        config.max_size = Some(100);
    });
    b.sync();
    assert_eq!(names(&b), Vec::<String>::new());

    b.reopen_with(Box::new(remote), |config| {
        config.excludes.clear();
        config.max_size = None;
    });
    b.sync();
    assert_eq!(b.tree(), a.tree());
}
