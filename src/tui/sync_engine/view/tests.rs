use std::time::Duration;

use brain_sync::TransferProgress;
use brain_sync::client::{Phase, Status};
use brain_sync::ledger::{PendingKind, PendingRow};
use brain_sync::runner::RunnerInfo;

use super::{
    RESTART_EVERY, SyncFooter, footer, reload_due, restart_due, status_lines, triage_gate_open,
};

const NOW: i64 = 1_763_500_000_000;

fn status(phase: Phase) -> Status {
    let mut status = Status::unprepared(Some(RunnerInfo {
        pid: 42,
        started_ms: NOW - 60_000,
        version: "test".to_owned(),
    }));
    status.prepared = true;
    status.phase = phase;
    status
}

fn upload(label: &str, bytes: u64) -> TransferProgress {
    TransferProgress {
        upload: true,
        label: label.to_owned(),
        bytes,
        total: Some(bytes),
    }
}

fn download(label: &str) -> TransferProgress {
    TransferProgress {
        upload: false,
        label: label.to_owned(),
        bytes: 10,
        total: Some(10),
    }
}

fn pending(path: &str, kind: PendingKind) -> PendingRow {
    PendingRow {
        path: path.to_owned(),
        kind,
        detail: String::new(),
        since: NOW,
    }
}

fn shown(activity: Option<&str>, warning: Option<&str>) -> SyncFooter {
    SyncFooter {
        activity: activity.map(str::to_owned),
        warning: warning.map(str::to_owned),
    }
}

#[test]
fn footer_text_for_each_status() {
    let backoff = Phase::Backoff {
        until_ms: NOW + 30_000,
        error: "listing the remote failed: connection refused\nmore detail".to_owned(),
    };
    let mut uploading = status(Phase::Publishing);
    uploading.transfers = vec![upload("notes/a.md", 4 * 1024 * 1024), upload("heads/x", 9)];
    let mut conflicts = status(Phase::Idle);
    conflicts.conflicts = 2;
    let mut one_pending = status(Phase::Idle);
    one_pending.pending = vec![
        pending("big.bin", PendingKind::Unreadable),
        pending("open.md", PendingKind::Protected),
    ];
    let mut everything = status(backoff.clone());
    everything.conflicts = 1;
    everything.pending = vec![
        pending("a", PendingKind::Changing),
        pending("b", PendingKind::InvalidTable),
    ];
    let mut busy_with_conflicts = status(Phase::Applying);
    busy_with_conflicts.conflicts = 3;
    let mut only_protected = status(Phase::Idle);
    only_protected.pending = vec![pending("open.md", PendingKind::Protected)];

    let cases = [
        ("idle", status(Phase::Idle), shown(None, None)),
        ("stopped", status(Phase::Stopped), shown(None, None)),
        ("unprepared", Status::unprepared(None), shown(None, None)),
        (
            "capturing",
            status(Phase::Capturing),
            shown(Some("↻ syncing: checking local changes"), None),
        ),
        (
            "publishing with a size",
            uploading,
            shown(Some("↻ syncing: uploading 1 file (4.0 MB)"), None),
        ),
        (
            "discovering",
            status(Phase::Discovering),
            shown(Some("↻ syncing: checking the remote"), None),
        ),
        (
            "applying",
            status(Phase::Applying),
            shown(Some("↻ syncing: applying"), None),
        ),
        (
            "backoff",
            status(backoff),
            shown(
                None,
                Some("⚠ sync retrying: listing the remote failed: connection refused"),
            ),
        ),
        (
            "conflicts",
            conflicts,
            shown(None, Some("⚠ 2 sync conflicts")),
        ),
        (
            "pending, protected paths not counted",
            one_pending,
            shown(None, Some("⚠ 1 file not syncing")),
        ),
        ("only protected", only_protected, shown(None, None)),
        (
            "backoff, conflicts and pending",
            everything,
            shown(
                None,
                Some(
                    "⚠ sync retrying: listing the remote failed: connection refused · 1 sync conflict · 2 files not syncing",
                ),
            ),
        ),
        (
            "a pass with conflicts",
            busy_with_conflicts,
            shown(Some("↻ syncing: applying"), Some("⚠ 3 sync conflicts")),
        ),
    ];
    for (name, status, expected) in cases {
        assert_eq!(footer(&status, NOW, false), expected, "{name}");
    }
}

#[test]
fn a_stopped_runner_with_changes_waiting_is_a_standing_warning() {
    let stopped = |outbox: u64| Status {
        prepared: true,
        outbox,
        ..Status::unprepared(None)
    };
    let mut with_conflicts = stopped(3);
    with_conflicts.conflicts = 1;
    let cases = [
        ("nothing waits", stopped(0), false, shown(None, None)),
        (
            "revisions wait",
            stopped(3),
            false,
            shown(None, Some("⚠ sync stopped with 3 changes waiting")),
        ),
        (
            "an edit the runner has not seen",
            stopped(0),
            true,
            shown(None, Some("⚠ sync stopped with changes waiting")),
        ),
        (
            "with conflicts",
            with_conflicts,
            false,
            shown(
                None,
                Some("⚠ sync stopped with 3 changes waiting · 1 sync conflict"),
            ),
        ),
        (
            "a live runner shows its own state",
            Status {
                outbox: 3,
                ..status(Phase::Idle)
            },
            true,
            shown(None, None),
        ),
    ];
    for (name, status, edited, expected) in cases {
        assert_eq!(footer(&status, NOW, edited), expected, "{name}");
    }
}

#[test]
fn a_stopped_runner_is_restarted_when_changes_wait_at_most_every_thirty_seconds() {
    let stopped = |outbox: u64| Status {
        prepared: true,
        outbox,
        ..Status::unprepared(None)
    };
    let soon = Some(Duration::from_secs(5));
    let later = Some(RESTART_EVERY);
    let cases: [(&str, Status, bool, Option<Duration>, bool); 7] = [
        ("nothing waits", stopped(0), false, None, false),
        ("revisions wait", stopped(2), false, None, true),
        ("the TUI just edited", stopped(0), true, None, true),
        ("asked moments ago", stopped(2), true, soon, false),
        ("asked thirty seconds ago", stopped(2), false, later, true),
        (
            "a live runner",
            Status {
                outbox: 2,
                ..status(Phase::Idle)
            },
            true,
            None,
            false,
        ),
        (
            "a runner on its way after an edit",
            stopped(0),
            true,
            Some(Duration::from_millis(500)),
            false,
        ),
    ];
    for (name, status, edited, since, expected) in cases {
        assert_eq!(restart_due(&status, edited, since), expected, "{name}");
    }
}

#[test]
fn a_long_backoff_error_is_cut() {
    let long = "x".repeat(200);
    let shown = footer(
        &status(Phase::Backoff {
            until_ms: NOW,
            error: long,
        }),
        NOW,
        false,
    )
    .warning
    .expect("a warning");
    assert_eq!(shown, format!("⚠ sync retrying: {}…", "x".repeat(60)));
}

#[test]
fn tasks_reload_when_the_apply_generation_rises() {
    let cases = [
        (None, 0, false),
        (None, 3, true),
        (Some(3), 3, false),
        (Some(3), 4, true),
        (Some(3), 9, true),
        (Some(9), 1, true),
    ];
    for (seen, latest, expected) in cases {
        assert_eq!(reload_due(seen, latest), expected, "{seen:?} -> {latest}");
    }
}

#[test]
fn the_triage_gate_opens_after_a_fresh_check_or_five_seconds() {
    let armed = NOW;
    let checked = |at: Option<i64>, phase: Phase| {
        let mut status = status(phase);
        status.last_check_ms = at;
        status
    };
    let mut downloading = checked(Some(armed + 10), Phase::Publishing);
    downloading.transfers = vec![download("notes/b.md")];
    let mut uploading = checked(Some(armed + 10), Phase::Publishing);
    uploading.transfers = vec![upload("notes/c.md", 100)];

    let soon = Duration::from_millis(400);
    let cases: [(&str, Duration, Option<Status>, bool); 10] = [
        (
            "no check yet",
            soon,
            Some(checked(None, Phase::Idle)),
            false,
        ),
        (
            "a check from before the TUI started",
            soon,
            Some(checked(Some(armed - 1), Phase::Idle)),
            false,
        ),
        (
            "a fresh check, idle",
            soon,
            Some(checked(Some(armed), Phase::Idle)),
            true,
        ),
        (
            "a fresh check, still applying",
            soon,
            Some(checked(Some(armed + 5), Phase::Applying)),
            false,
        ),
        (
            "a fresh check with a download running",
            soon,
            Some(downloading),
            false,
        ),
        (
            "a fresh check during a long upload",
            soon,
            Some(uploading),
            true,
        ),
        ("unreadable status", soon, None, false),
        (
            "five seconds, no check",
            Duration::from_secs(5),
            Some(checked(None, Phase::Discovering)),
            true,
        ),
        (
            "five seconds, still applying",
            Duration::from_secs(6),
            Some(checked(Some(armed + 5), Phase::Applying)),
            true,
        ),
        (
            "five seconds, unreadable",
            Duration::from_secs(5),
            None,
            true,
        ),
    ];
    for (name, elapsed, status, expected) in cases {
        assert_eq!(
            triage_gate_open(elapsed, armed, status.as_ref()),
            expected,
            "{name}"
        );
    }
}

#[test]
fn the_status_modal_shows_the_status_report_as_plain_text() {
    let mut idle = status(Phase::Idle);
    idle.conflicts = 1;
    let lines = status_lines("family", &idle, NOW);

    assert_eq!(lines[0], "Sync status of family (protocol 2)");
    assert!(lines.iter().any(|line| line.contains("running (pid 42)")));
    assert!(lines.iter().any(|line| line.contains("1 conflict")));
    assert!(lines.iter().all(|line| !line.contains('\u{1b}')));
}
