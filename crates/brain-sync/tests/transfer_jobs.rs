//! How transfer jobs are run (plan unit M2.5): the control slot shared by
//! publish and discover, a remote that lost its jobs, retries, progress, the
//! head file, and the cost of finding blobs to upload. On the in-memory
//! remote. Tests wait for conditions, never for time.

mod support;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use brain_sync::testing::{Hooks, MemoryRemote};
use brain_sync::{RemoteError, StepReport, TransferProgress, Work, layout};
use support::recording::Recording;
use support::replica::{Replica, T0, wait_until};
use support::slots::{
    captured, large, last_seq, object_key, paths, published, replica, step, stream,
};

#[test]
fn a_publish_does_not_wait_for_a_discover_cycle_to_finish() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    b.write("b0.md", "b0\n", T0);
    b.sync();
    for name in ["a1.md", "a2.md", "a3.md"] {
        a.write(name, "a\n", T0);
        a.sync();
    }
    let (recording, gets) = Recording::new(Box::new(remote));
    b.reopen(Box::new(recording));
    wait_until(|| {
        step(&mut b);
        gets.under("heads/") == 1
    });
    // Capture runs while discover fetches A's stream, so the publisher must
    // read its own head through the same control slot.
    b.write("b1.md", "b1\n", T0 + 1);
    b.sync();
    let keys = gets.keys();
    let own = layout::head(&stream(&b));
    let own_at = keys
        .iter()
        .position(|key| *key == own)
        .expect("own head read");
    let last_segment = keys
        .iter()
        .rposition(|key| key.starts_with(&format!("logs/{}/", stream(&a))))
        .expect("A's segments read");
    assert!(own_at < last_segment, "{keys:#?}");
    a.sync();
    assert_eq!(b.tree(), a.tree());
}

#[test]
fn an_own_head_check_without_a_head_never_holds_the_control_slot() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let mut b = replica(&remote, "hw-b");
    a.write("a0.md", "a0\n", T0);
    a.sync();
    // Contacted, with no head of its own.
    b.sync();
    a.write("a1.md", "a1\n", T0 + 1);
    a.sync();
    let a_head = layout::head(&stream(&a));
    remote.hold(&a_head);
    // Discover holds the control download slot on A's head.
    for _ in 0..5 {
        step(&mut b);
    }
    b.write("b1.md", "b1\n", T0 + 2);
    for _ in 0..5 {
        step(&mut b);
    }
    remote.release(&a_head);
    b.sync();
    a.sync();
    assert_eq!(b.tree(), a.tree());
    assert_eq!(b.read("b1.md").as_deref(), Some("b1\n"));
}

#[test]
fn a_head_file_is_replaced_never_rewritten_in_place() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.sync();
    let file = a.dir.path().join("state/outgoing/head.json");
    remote.hold("heads/");
    a.write("a.md", "a\n", T0);
    wait_until(|| {
        step(&mut a);
        file.exists()
    });
    let first = fs::metadata(&file).expect("the head file").ino();
    let puts = remote.counts().puts;
    // The restarted daemon lost the head upload: it is written and put again.
    remote.bump_generation();
    wait_until(|| {
        step(&mut a);
        remote.counts().puts > puts
    });
    let second = fs::metadata(&file).expect("the head file").ino();
    assert_ne!(
        first, second,
        "an upload still reading the old file keeps whole bytes"
    );
    remote.release("heads/");
    a.sync();
    assert_eq!(last_seq(&remote, stream(&a)), 1);
}

/// A replica whose first head upload runs, held, with every step polling
/// it.
fn held_head_upload(remote: &MemoryRemote) -> Replica {
    let mut a = replica(remote, "hw-a");
    a.sync();
    a.engine.set_test_hooks(Hooks {
        unpaced_polls: true,
        ..Hooks::default()
    });
    remote.hold("heads/");
    a.write("a1.md", "one\n", T0);
    let file = a.dir.path().join("state/outgoing/head.json");
    wait_until(|| {
        step(&mut a);
        file.exists()
    });
    a
}

fn garbled() -> RemoteError {
    RemoteError::Other("a reply rclone garbled".to_owned())
}

/// Final review B8: a failed poll used to free the slot with the job still
/// running, so an old head could land over a newer one.
#[test]
fn an_upload_whose_poll_failed_never_lands_over_a_newer_head() {
    let remote = MemoryRemote::new();
    let mut a = held_head_upload(&remote);
    let s = stream(&a);
    remote.fail_polls("heads/", 1, garbled());
    assert!(a.engine.step(&Work::all()).is_err(), "the head poll fails");
    remote.release("heads/");
    a.sync();
    a.write("a2.md", "two\n", T0 + 1);
    a.sync();
    assert_eq!(last_seq(&remote, s), 2);
    // The daemon finishes whatever it still runs.
    remote.run_jobs();
    assert_eq!(last_seq(&remote, s), 2, "the old head was stopped");
}

#[test]
fn a_head_poll_the_remote_cannot_answer_keeps_its_upload() {
    let remote = MemoryRemote::new();
    let mut a = held_head_upload(&remote);
    let s = stream(&a);
    let puts = remote.counts().puts;
    remote.fail_polls(
        "heads/",
        1,
        RemoteError::Unavailable("a slow reply".to_owned()),
    );
    for _ in 0..5 {
        step(&mut a);
    }
    assert_eq!(remote.counts().puts, puts, "the same upload, not a second");
    remote.release("heads/");
    a.sync();
    assert_eq!(remote.counts().puts, puts);
    assert_eq!(last_seq(&remote, s), 1);
}

#[test]
fn a_failed_poll_holds_the_slot_until_its_job_is_stopped() {
    let remote = MemoryRemote::new();
    let mut a = held_head_upload(&remote);
    let s = stream(&a);
    let puts = remote.counts().puts;
    remote.fail_polls("heads/", 1, garbled());
    remote.fail_cancels(u32::MAX);
    assert!(a.engine.step(&Work::all()).is_err(), "the head poll fails");
    for _ in 0..5 {
        step(&mut a);
    }
    assert_eq!(
        remote.counts().puts,
        puts,
        "no second head while the first may still run"
    );
    remote.fail_cancels(0);
    remote.release("heads/");
    a.sync();
    assert_eq!(remote.counts().puts, puts + 1, "put again once stopped");
    a.write("a2.md", "two\n", T0 + 1);
    a.sync();
    remote.run_jobs();
    assert_eq!(last_seq(&remote, s), 2, "the old head never lands");
}

/// Final review B8: rclone's `job/stop` only asks. A stopped job keeps its
/// slot until a poll shows it ended.
#[test]
fn a_stopped_upload_keeps_its_slot_until_it_has_ended() {
    let remote = MemoryRemote::new();
    let mut a = held_head_upload(&remote);
    let s = stream(&a);
    let puts = remote.counts().puts;
    remote.delay_stops(true);
    remote.fail_polls("heads/", 1, garbled());
    assert!(a.engine.step(&Work::all()).is_err(), "the head poll fails");
    for _ in 0..5 {
        step(&mut a);
    }
    assert_eq!(
        remote.counts().puts,
        puts,
        "no second head while the first runs on"
    );
    remote.end_stops();
    remote.release("heads/");
    a.sync();
    assert_eq!(remote.counts().puts, puts + 1, "put again once it ended");
    a.write("a2.md", "two\n", T0 + 1);
    a.sync();
    remote.run_jobs();
    assert_eq!(last_seq(&remote, s), 2);
}

#[test]
fn a_new_generation_forgets_a_job_being_stopped() {
    let remote = MemoryRemote::new();
    let mut a = held_head_upload(&remote);
    let s = stream(&a);
    let puts = remote.counts().puts;
    remote.fail_polls("heads/", 1, garbled());
    remote.fail_cancels(u32::MAX);
    assert!(a.engine.step(&Work::all()).is_err(), "the head poll fails");
    step(&mut a);
    assert_eq!(remote.counts().puts, puts, "the stop is not confirmed");
    // A restarted daemon lost the job, and no stop is ever confirmed.
    remote.bump_generation();
    remote.release("heads/");
    a.sync();
    assert_eq!(remote.counts().puts, puts + 1);
    assert_eq!(last_seq(&remote, s), 1);
}

#[test]
fn waiting_uploads_do_not_rescan_the_outbox_every_step() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.sync();
    let examined = Arc::new(AtomicUsize::new(0));
    a.engine.set_test_hooks(Hooks {
        blobs_examined: Some(Arc::clone(&examined)),
        ..Hooks::default()
    });
    remote.hold("objects/");
    for n in 0..3_000 {
        a.write(&format!("d{:02}/f{n}.md", n / 100), &format!("{n}\n"), T0);
    }
    captured(&mut a, 3);
    // The small slot is busy with its first batch; the large slot is free
    // but there is nothing large to start.
    for _ in 0..20 {
        a.engine
            .step(&Work {
                capture: brain_sync::Capture::None,
                ..Work::all()
            })
            .expect("a step");
    }
    let seen = examined.load(Ordering::SeqCst);
    assert!(seen <= 2 * 3_000, "{seen} blobs examined");
    remote.release("objects/");
    a.sync();
    assert_eq!(last_seq(&remote, stream(&a)), 3);
}

#[test]
fn a_changed_generation_restarts_transfers() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.sync();
    let puts = remote.counts().puts;
    let big = large("big");
    remote.hold(&object_key(&big));
    a.write("big.bin", &big, T0);
    wait_until(|| {
        step(&mut a);
        remote.counts().puts == puts + 1
    });
    remote.bump_generation();
    wait_until(|| {
        step(&mut a);
        remote.counts().puts == puts + 2
    });
    remote.release(&object_key(&big));
    a.sync();
    assert_eq!(
        published(&remote, stream(&a)),
        vec![(1, paths(&["big.bin"]))]
    );
}

#[test]
fn a_failed_upload_is_retried_while_other_work_continues() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    a.sync();
    let big = large("big");
    remote.fail_jobs(&object_key(&big), 1);
    a.write("big.bin", &big, T0);
    a.write("small.md", "small\n", T0);
    let s = stream(&a);
    wait_until(|| {
        step(&mut a);
        last_seq(&remote, s) == 1
    });
    assert_eq!(published(&remote, s), vec![(1, paths(&["small.md"]))]);

    // The retry waits one second on the engine's clock.
    let puts = remote.counts().puts;
    for _ in 0..5 {
        step(&mut a);
    }
    assert_eq!(remote.counts().puts, puts, "not retried yet");
    a.clock.advance(1_000);
    a.sync();
    assert_eq!(
        published(&remote, s),
        vec![(1, paths(&["small.md"])), (2, paths(&["big.bin"]))]
    );
}

/// M4.2: a remote call that fails at any point of a publish is the step's
/// error, and later steps finish the publish. The runner retries a failed
/// step; a blob whose upload could not even start must not be skipped.
#[test]
fn a_failed_remote_call_anywhere_in_a_publish_is_retried_to_completion() {
    for failures in 1..=12 {
        let remote = MemoryRemote::new();
        let mut a = replica(&remote, "hw-a");
        a.sync();
        a.write("small.md", "small\n", T0);
        a.write("big.bin", &large("big"), T0);
        remote.fail_next(failures);
        wait_until(|| {
            a.clock.advance(1_000);
            a.engine
                .step(&Work::all())
                .is_ok_and(|report| report.settled)
        });
        assert!(
            remote.object(&object_key("small\n")).is_some(),
            "{failures} failures"
        );
        assert!(
            remote.object(&object_key(&large("big"))).is_some(),
            "{failures} failures"
        );
    }
}

/// M4.2: the same for discover and the downloads of materialize.
#[test]
fn a_failed_remote_call_anywhere_in_a_fetch_is_retried_to_completion() {
    for failures in 1..=12 {
        let remote = MemoryRemote::new();
        let mut a = replica(&remote, "hw-a");
        let mut b = replica(&remote, "hw-b");
        b.sync();
        a.write("small.md", "small\n", T0);
        a.write("big.bin", &large("big"), T0);
        a.sync();
        remote.fail_next(failures);
        wait_until(|| {
            b.clock.advance(1_000);
            b.engine
                .step(&Work::all())
                .is_ok_and(|report| report.settled)
                && b.tree().len() == 2
        });
        assert_eq!(b.read("small.md").as_deref(), Some("small\n"), "{failures}");
    }
}

#[test]
fn transfer_progress_is_reported() {
    let remote = MemoryRemote::new();
    let mut a = replica(&remote, "hw-a");
    let big = large("big");
    remote.hold(&object_key(&big));
    a.write("big.bin", &big, T0);
    let mut report = StepReport::default();
    wait_until(|| {
        report = step(&mut a);
        report
            .transfers
            .iter()
            .any(|transfer| transfer.label == "big.bin")
    });
    assert_eq!(
        report.transfers,
        vec![TransferProgress {
            upload: true,
            label: "big.bin".to_owned(),
            bytes: 0,
            total: Some(big.len() as u64),
        }]
    );
}
