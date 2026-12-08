use brain_sync::TransferProgress;
use brain_sync::runner::{PassCounts, RunnerInfo};

use super::*;

fn status(phase: Phase, transfers: Vec<TransferProgress>) -> Status {
    Status {
        runner: Some(RunnerInfo {
            pid: 1,
            started_ms: 0,
            version: "test".to_owned(),
        }),
        phase,
        transfers,
        ..Status::unprepared(None)
    }
}

fn moving(upload: bool, label: &str) -> TransferProgress {
    TransferProgress {
        upload,
        label: label.to_owned(),
        bytes: 1_024,
        total: Some(4_096),
    }
}

#[test]
fn phases_are_narrated_once_each_in_pass_order() {
    let now = Instant::now();
    let mut narrator = Narrator::new(RequestKind::Sync);
    assert_eq!(
        narrator.start("family"),
        "Checking local changes in family…"
    );
    let mut lines = Vec::new();
    for phase in [
        status(Phase::Capturing, Vec::new()),
        status(Phase::Publishing, vec![moving(true, "notes/a.md")]),
        status(Phase::Discovering, Vec::new()),
        status(Phase::Publishing, vec![moving(true, "notes/b.md")]),
        status(Phase::Applying, Vec::new()),
        status(Phase::Applying, vec![moving(false, "2 files")]),
        status(Phase::Idle, Vec::new()),
    ] {
        lines.extend(narrator.observe(&phase, now));
    }
    assert_eq!(
        lines,
        [
            "Uploading 1 file (4.0 KB)…",
            "Checking the remote…",
            "Applying 2 files (4.0 KB)…"
        ]
    );
}

#[test]
fn a_push_and_a_pull_narrate_only_their_own_phases() {
    let now = Instant::now();
    let check = status(Phase::Discovering, Vec::new());
    let upload = status(Phase::Publishing, vec![moving(true, "a.md")]);

    let mut push = Narrator::new(RequestKind::Publish);
    push.start("family");
    assert_eq!(push.observe(&check, now).len(), 0);
    assert_eq!(push.observe(&upload, now).len(), 1);

    let mut pull = Narrator::new(RequestKind::Discover);
    assert_eq!(
        pull.start("family"),
        "Checking the remote for changes to family…"
    );
    assert_eq!(pull.observe(&upload, now).len(), 0);
    assert!(pull.observe(&check, now).is_empty(), "already announced");
}

#[test]
fn a_long_transfer_reports_progress_at_most_every_ten_seconds() {
    let start = Instant::now();
    let upload = status(Phase::Publishing, vec![moving(true, "big.bin")]);
    let mut narrator = Narrator::new(RequestKind::Publish);
    narrator.start("family");
    assert_eq!(narrator.observe(&upload, start).len(), 1);
    assert_eq!(
        narrator
            .observe(&upload, start + Duration::from_secs(9))
            .len(),
        0
    );
    assert_eq!(
        narrator.observe(&upload, start + PROGRESS_EVERY),
        ["  big.bin: 1.0 KB of 4.0 KB"]
    );
    assert_eq!(
        narrator
            .observe(&upload, start + Duration::from_secs(15))
            .len(),
        0
    );
}

#[test]
fn the_summary_names_what_the_request_covered() {
    let mut done = status(Phase::Idle, Vec::new());
    done.last_pass = Some(PassCounts {
        captured: 1,
        published: 1,
        discovered: 2,
        applied: 2,
    });
    done.conflicts = 1;
    assert_eq!(
        summary(RequestKind::Sync, None, &done),
        "Sync complete: published 1 revision, applied 2 files, 0 paths not syncing, 1 conflict."
    );
    assert_eq!(
        summary(RequestKind::Publish, None, &done),
        "Push complete: published 1 revision, 0 paths not syncing, 1 conflict."
    );
    assert_eq!(
        summary(RequestKind::Discover, None, &done),
        "Pull complete: applied 2 files, 0 paths not syncing, 1 conflict."
    );
}

#[test]
fn the_summary_reports_the_pass_that_served_the_request() {
    let mut later = status(Phase::Idle, Vec::new());
    later.last_pass = Some(PassCounts::default());
    let served = PassCounts {
        published: 1,
        ..PassCounts::default()
    };
    assert_eq!(
        summary(RequestKind::Sync, Some(served), &later),
        "Sync complete: published 1 revision, applied 0 files, 0 paths not syncing, 0 conflicts."
    );
}
