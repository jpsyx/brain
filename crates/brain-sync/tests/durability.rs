//! What a power cut may leave (final branch review, I3): the commits whose
//! effects happen right after them (a placement, an apply row) are durable,
//! so the state that survives is at least the one right after them; and a
//! file in staging that no surviving row names is kept aside, never
//! deleted. A power cut itself cannot be simulated here: these tests restore
//! the ledger the durable commits guarantee, or remove the row a lost commit
//! would have taken with it. Tests wait for conditions, never for time.

mod support;

use std::fs;
use std::path::Path;

use brain_sync::testing::{CrashPoint, Crashed, Hooks, MemoryRemote};
use brain_sync::{StepReport, layout};
use serde_json::Value as Json;
use support::replica::{Replica, T0, fetch};
use support::slots::{self, stream};
use support::streams::{assert_contiguous, memory_segments};

fn crash_at(replica: &mut Replica, point: CrashPoint) {
    replica.engine.set_test_hooks(Hooks {
        crash_at: Some(point),
        ..Hooks::default()
    });
}

fn assert_crashed(result: anyhow::Result<StepReport>, point: CrashPoint) {
    let error = result.expect_err("the step crashes");
    let crashed = error
        .downcast_ref::<Crashed>()
        .unwrap_or_else(|| panic!("not a test crash at {point:?}: {error:#}"));
    assert_eq!(crashed.0, point);
}

/// Copies every `ledger.db*` file from `from` to `to`, replacing what `to`
/// held.
fn copy_ledger(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for dir in [to, from] {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_owned();
            if !name.to_string_lossy().starts_with("ledger.db") {
                continue;
            }
            if dir == to {
                fs::remove_file(&path).unwrap();
            } else {
                fs::copy(&path, to.join(name)).unwrap();
            }
        }
    }
}

/// The first sequence of the oldest segment `stream`'s head lists.
fn first_listed(remote: &MemoryRemote, stream: brain_sync::StreamId) -> u64 {
    let head: Json =
        serde_json::from_slice(&fetch(remote, &layout::head(&stream))).expect("a head");
    head["segments"][0]["first"]
        .as_u64()
        .expect("a first sequence")
}

#[test]
fn a_power_cut_after_a_segment_upload_keeps_its_placement() {
    let remote = MemoryRemote::new();
    let mut a = slots::replica(&remote, "hw-a");
    let snapshot = a.dir.path().join("snapshot");
    a.write("one.md", "one\n", T0);
    crash_at(&mut a, CrashPoint::AfterPlace);
    assert_crashed(a.try_sync(), CrashPoint::AfterPlace);
    // What a power cut can no longer take back: the placement.
    a.stopped(Box::new(remote.clone()), |state| {
        copy_ledger(state, &snapshot);
    });
    crash_at(&mut a, CrashPoint::AfterSegmentPut);
    assert_crashed(a.try_sync(), CrashPoint::AfterSegmentPut);
    a.stopped(Box::new(remote.clone()), |state| {
        copy_ledger(&snapshot, state);
    });

    a.write("two.md", "two\n", T0 + 1);
    a.sync();
    // Enough single-revision segments that the head no longer lists the
    // first one, so a new reader picks segments from the listing.
    let mut n = 0;
    while first_listed(&remote, stream(&a)) == 1 {
        assert!(n < 500, "the head kept listing sequence 1");
        a.write(&format!("more/{n}.md"), &format!("{n}\n"), T0 + 2);
        a.sync();
        n += 1;
    }

    let mut b = slots::replica(&remote, "hw-b");
    b.sync();
    assert_eq!(b.tree(), a.tree());
    assert_eq!(b.read("one.md").as_deref(), Some("one\n"));
    let rows = b.engine.pending().unwrap();
    assert!(rows.is_empty(), "{rows:?}");
    let segments = memory_segments(&remote);
    let streams = assert_contiguous(&segments);
    assert_eq!(streams.values().sum::<usize>(), n + 2, "{streams:?}");
}

#[test]
fn a_displaced_file_whose_apply_row_was_lost_is_kept_aside() {
    let remote = MemoryRemote::new();
    let mut a = slots::replica(&remote, "hw-a");
    let mut b = slots::replica(&remote, "hw-b");
    a.write("x.md", "one\n", T0);
    a.sync();
    b.sync();
    a.write("x.md", "two\n", T0 + 1);
    a.sync();
    crash_at(&mut b, CrashPoint::AfterSwap);
    assert_crashed(b.try_sync(), CrashPoint::AfterSwap);

    // The swap reached the disk and the apply row did not.
    b.stopped(Box::new(remote), |state| {
        let ledger = rusqlite::Connection::open(state.join(brain_sync::ledger::FILE)).unwrap();
        assert_eq!(ledger.execute("DELETE FROM applies", []).unwrap(), 1);
    });

    let quarantine = b.dir.path().join("staging/quarantine");
    let kept: Vec<Vec<u8>> = fs::read_dir(&quarantine)
        .map(|entries| {
            entries
                .map(|entry| fs::read(entry.unwrap().path()).unwrap())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(kept, [b"one\n".to_vec()], "the displaced bytes survive");
    let install = fs::read_dir(b.dir.path().join("staging/install")).unwrap();
    assert_eq!(install.count(), 0, "nothing is left in the install folder");
}
