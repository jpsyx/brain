//! Crash recovery (plan unit M2.7, design 4.11): a crash at any point loses
//! nothing and repeats nothing. The in-memory tests wait for conditions,
//! never for time. The kill test is the one place process timing is used.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use brain_sync::remote::daemon::find_rclone;
use brain_sync::testing::{CrashPoint, Crashed, Hooks, MemoryRemote, Rng};
use brain_sync::{Digest, StepReport};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use support::example::{self, Reaper, Space};
use support::replica::{Replica, T0, wait_until};
use support::scenarios::{join_tree, most_candidates};
use support::slots::{self, large, object_key, paths, published, stream};
use support::streams::{assert_contiguous, directory_segments, memory_segments};

/// The directories that hold only work in progress.
const TRANSIENT: [&str; 5] = [
    "state/outgoing",
    "state/incoming",
    "staging/incoming",
    "staging/install",
    "staging/displaced",
];

fn crash_at(point: CrashPoint) -> Hooks {
    Hooks {
        crash_at: Some(point),
        ..Hooks::default()
    }
}

fn assert_crashed(result: anyhow::Result<StepReport>, point: CrashPoint) {
    let error = result.expect_err("the step crashes");
    let crashed = error
        .downcast_ref::<Crashed>()
        .unwrap_or_else(|| panic!("not a test crash at {point:?}: {error:#}"));
    assert_eq!(crashed.0, point);
}

/// True when the point is reached by the replica that writes the change,
/// false when by the one that receives it.
const fn on_the_writer(point: CrashPoint) -> bool {
    match point {
        CrashPoint::AfterStage
        | CrashPoint::AfterLocalRevision
        | CrashPoint::AfterBlobPut
        | CrashPoint::AfterPlace
        | CrashPoint::AfterSegmentPut
        | CrashPoint::AfterHeadPut => true,
        CrashPoint::AfterSegmentInsert
        | CrashPoint::AfterBlobGet
        | CrashPoint::AfterApplyJournal
        | CrashPoint::AfterSwap
        | CrashPoint::AfterApplyCommit
        | CrashPoint::AfterTableWrite => false,
    }
}

fn assert_transient_empty(replica: &Replica, point: CrashPoint) {
    for dir in TRANSIENT {
        let left: Vec<_> = fs::read_dir(replica.dir.path().join(dir))
            .map(|entries| entries.map(|entry| entry.unwrap().file_name()).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "{point:?}: {dir} still holds {left:?}");
    }
}

#[test]
fn a_crash_at_every_point_recovers() {
    for point in CrashPoint::ALL {
        let remote = MemoryRemote::new();
        let mut a = slots::replica(&remote, "hw-a");
        let mut b = slots::replica(&remote, "hw-b");
        a.write("notes/one.md", "one\n", T0);
        a.write("notes/two.md", "two\n", T0 + 1);
        a.write("big.bin", &large("big"), T0 + 2);
        let crashing = if on_the_writer(point) {
            &mut a
        } else {
            a.sync();
            &mut b
        };
        crashing.engine.set_test_hooks(crash_at(point));
        assert_crashed(crashing.try_sync(), point);
        crashing.reopen(Box::new(remote.clone()));

        a.sync();
        b.sync();
        a.sync();
        assert_eq!(a.tree().len(), 3, "{point:?}");
        assert_eq!(a.tree(), b.tree(), "{point:?}");
        let streams = assert_contiguous(&memory_segments(&remote));
        assert_eq!(streams.values().sum::<usize>(), 2, "{point:?}: {streams:?}");
        assert_transient_empty(&a, point);
        assert_transient_empty(&b, point);
    }
}

/// A crash after a deletion's revision and before its index update leaves
/// the old entry. Saving the old bytes again is a new edit, not a clean file
/// (simulation seeds 1653 and 2756).
#[test]
fn saving_the_bytes_a_stale_entry_names_after_a_crash_is_an_edit() {
    let remote = MemoryRemote::new();
    let mut a = slots::replica(&remote, "hw-a");
    let mut b = slots::replica(&remote, "hw-b");
    a.write("notes/one.md", "one\n", T0);
    a.sync();
    b.sync();
    a.delete("notes/one.md");
    a.engine
        .set_test_hooks(crash_at(CrashPoint::AfterLocalRevision));
    assert_crashed(a.try_sync(), CrashPoint::AfterLocalRevision);
    a.reopen(Box::new(remote));
    a.write("notes/one.md", "one\n", T0 + 5_000);

    a.sync();
    b.sync();
    a.sync();
    assert_eq!(a.read("notes/one.md").as_deref(), Some("one\n"));
    assert_eq!(a.tree(), b.tree());
}

#[test]
fn a_crash_during_a_held_large_upload_resumes_it() {
    let remote = MemoryRemote::new();
    let mut a = slots::replica(&remote, "hw-a");
    let big = large("big");
    remote.hold(&object_key(&big));
    a.write("big.bin", &big, T0);
    a.write("small.md", "small\n", T0 + 1);
    let s = stream(&a);
    // The small revision is published while the large upload runs.
    a.engine.set_test_hooks(crash_at(CrashPoint::AfterHeadPut));
    assert_crashed(a.try_sync(), CrashPoint::AfterHeadPut);
    assert!(
        !remote.keys().contains(&object_key(&big)),
        "still uploading"
    );

    a.reopen(Box::new(remote.clone()));
    remote.release(&object_key(&big));
    a.sync();
    assert_eq!(
        published(&remote, s),
        vec![(1, paths(&["small.md"])), (2, paths(&["big.bin"]))]
    );
    assert_contiguous(&memory_segments(&remote));
    let mut b = slots::replica(&remote, "hw-b");
    b.sync();
    assert_eq!(b.tree(), a.tree());
}

#[test]
fn losing_the_state_directory_rejoins_without_conflicts() {
    let remote = MemoryRemote::new();
    let mut a = slots::replica(&remote, "hw-a");
    let mut b = slots::replica(&remote, "hw-b");
    for (path, content) in join_tree() {
        a.write(&path, &content, T0);
    }
    a.sync();
    b.sync();
    let old = stream(&b);
    // A file created while the state was missing. (An edit of a synced
    // file then is concurrent with its winner, as in any join.)
    let created = b.root().join("new.md");
    b.stopped(Box::new(remote.clone()), |state| {
        fs::remove_dir_all(state).expect("delete the state directory");
        fs::write(&created, "made while the state was lost\n").expect("write a file");
    });
    let new = stream(&b);
    assert_ne!(new, old, "a new stream is minted");

    let report = b.sync();
    assert!(report.applied.is_empty(), "{:?}", report.applied);
    assert_eq!(report.published, 1);
    assert_eq!(published(&remote, new), vec![(1, paths(&["new.md"]))]);
    assert_eq!(most_candidates(&b), 1, "no conflicts");
    a.sync();
    assert_eq!(a.tree(), b.tree());
    assert_eq!(most_candidates(&a), 1);
    assert_contiguous(&memory_segments(&remote));
}

#[test]
fn leftovers_no_ledger_row_names_are_removed_at_open() {
    let remote = MemoryRemote::new();
    let mut a = slots::replica(&remote, "hw-a");
    remote.hold("objects/");
    a.write("a.md", "one\n", T0);
    slots::captured(&mut a, 1);
    let digest = Digest(Sha256::digest(b"one\n").into());
    let staged = a
        .dir
        .path()
        .join("staging/objects")
        .join(&digest.to_string()[..2]);
    let stray_blob = staged.join("ab".repeat(32));
    let strays = [
        a.dir.path().join("state/outgoing/stray.jsonl"),
        a.dir.path().join("state/incoming/head-stray.json"),
        a.dir.path().join("staging/incoming/stray.part"),
        stray_blob,
    ];
    a.stopped(Box::new(remote.clone()), |_| {
        fs::remove_file(staged.join(digest.to_string())).expect("lose the staged blob");
        for stray in &strays {
            fs::create_dir_all(stray.parent().unwrap()).unwrap();
            fs::write(stray, "left behind\n").unwrap();
        }
    });
    for stray in &strays {
        assert!(!stray.exists(), "{} was left", stray.display());
    }
    let blob = a.engine.ledger().blob(digest).unwrap().expect("a blob row");
    assert!(!blob.staged, "a staged row with no file is unstaged");

    remote.release("objects/");
    a.sync();
    let mut b = slots::replica(&remote, "hw-b");
    b.sync();
    assert_eq!(b.read("a.md").as_deref(), Some("one\n"));
}

/// True once `pid` is gone or a zombie nobody waited for.
fn exited(pid: u32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("run ps");
    let stat = String::from_utf8_lossy(&out.stdout);
    stat.trim().is_empty() || stat.trim_start().starts_with('Z')
}

#[test]
fn a_stale_daemon_on_the_socket_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let remote = dir.path().join("remote");
    let state = dir.path().join("state");
    let Some(first) = support::local_daemon(&remote, &state) else {
        return;
    };
    let pid = first.pid();
    // A killed runner leaves its daemon running.
    std::mem::forget(first);
    let second = support::local_daemon(&remote, &state).expect("rclone is on PATH");
    wait_until(|| exited(pid));
    second
        .rc_raw("rc/noop", &json!({}))
        .expect("the new daemon answers");
}

/// One workspace's files as the test wrote them.
type Model = BTreeMap<String, String>;

/// Writes one to three files under `<prefix>/` and sometimes deletes one,
/// at most `deletes_left` deletions in all.
fn mutate(
    rng: &mut Rng,
    space: &Space,
    prefix: &str,
    round: u64,
    model: &mut Model,
    deletes_left: &mut u32,
) {
    for n in 0..=rng.below(3) {
        let path = format!("{prefix}/f{}.md", rng.below(12));
        let content = format!("{prefix} round {round} write {n}\n");
        let full = space.root.join(&path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(&full, &content).unwrap();
        model.insert(path, content);
    }
    if *deletes_left > 0 && rng.chance(1, 3) {
        let victims: Vec<String> = model.keys().cloned().collect();
        if !victims.is_empty() {
            let victim = &victims[usize::try_from(rng.below(victims.len() as u64)).unwrap()];
            fs::remove_file(space.root.join(victim)).unwrap();
            model.remove(victim);
            *deletes_left -= 1;
        }
    }
}

fn tree(root: &Path) -> Model {
    fn walk(root: &Path, dir: &Path, out: &mut Model) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                out.insert(rel, fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut out = Model::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn killing_the_process_at_random_times_loses_nothing() {
    if find_rclone().is_none() {
        eprintln!("skipping: rclone not on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let _reaper = Reaper(dir.path());
    let home = dir.path().join("home");
    let remote = dir.path().join("remote");
    fs::create_dir_all(home.join(".config")).unwrap();
    fs::create_dir_all(&remote).unwrap();
    let spaces = [Space::new(dir.path(), "a"), Space::new(dir.path(), "b")];
    let mut models = [Model::new(), Model::new()];
    let mut deletes_left = [8_u32, 8];
    let mut rng = Rng::new(0x5eed_2027);
    example::binary();

    for round in 0..20 {
        for (index, prefix) in ["a", "b"].into_iter().enumerate() {
            mutate(
                &mut rng,
                &spaces[index],
                prefix,
                round,
                &mut models[index],
                &mut deletes_left[index],
            );
        }
        let mut runs: Vec<(u64, std::process::Child)> = spaces
            .iter()
            .map(|space| (rng.below(401), example::spawn(space, &remote, &home)))
            .collect();
        runs.sort_by_key(|(after, _)| *after);
        let mut slept = 0;
        for (after, mut child) in runs {
            thread::sleep(Duration::from_millis(after - slept));
            slept = after;
            child.kill().expect("kill the example");
            child.wait().expect("reap the example");
        }
    }

    for index in [0, 1, 0] {
        example::once(&spaces[index], &remote, &home);
    }
    let expected: Model = models
        .iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    assert_eq!(tree(&spaces[0].root), expected);
    assert_eq!(tree(&spaces[1].root), expected);
    assert_contiguous(&directory_segments(&remote));
}
