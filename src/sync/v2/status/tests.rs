use brain_sync::runner::RunnerInfo;

use super::*;

const NOW: i64 = 1_800_000_000_000;

fn status(phase: Phase) -> Status {
    Status {
        runner: Some(RunnerInfo {
            pid: 4242,
            started_ms: NOW - 60_000,
            version: "test".to_owned(),
        }),
        phase,
        ..Status::unprepared(None)
    }
}

fn upload(label: &str, total: u64) -> TransferProgress {
    TransferProgress {
        upload: true,
        label: label.to_owned(),
        bytes: total / 2,
        total: Some(total),
    }
}

fn pending(path: &str, kind: PendingKind, detail: &str) -> PendingRow {
    PendingRow {
        path: path.to_owned(),
        kind,
        detail: detail.to_owned(),
        since: NOW,
    }
}

#[test]
fn status_text_for_each_phase() {
    let transfers = [upload("3 files", 3_072), upload("notes/a.md", 1_024)];
    let table = [
        (Phase::Idle, "idle"),
        (Phase::Capturing, "checking local changes"),
        (Phase::Publishing, "uploading 4 files (4.0 KB)"),
        (Phase::Discovering, "checking the remote"),
        (Phase::Applying, "applying"),
        (
            Phase::Backoff {
                until_ms: NOW + 12_000,
                error: "the remote is down".to_owned(),
            },
            "retrying in 12 s after: the remote is down",
        ),
        (Phase::Stopped, "not running"),
    ];
    for (phase, text) in table {
        assert_eq!(phase_text(&phase, &transfers, NOW), text);
        let mut shown = status(phase);
        shown.transfers = transfers.to_vec();
        let report = render("family", &shown, NOW, Theme::dark(false));
        assert!(report.contains(text), "{report}");
    }
}

#[test]
fn the_report_names_every_field_the_plan_lists() {
    let mut shown = status(Phase::Publishing);
    shown.last_check_ms = Some(NOW - 300_000);
    shown.last_publish_ms = Some(NOW - 2_000);
    shown.outbox = 2;
    shown.conflicts = 1;
    shown.transfers = vec![upload("big.bin", 4 * 1_024 * 1_024)];
    shown.pending = (0..12)
        .map(|n| {
            pending(
                &format!("notes/{n:02}.md"),
                PendingKind::Unreadable,
                "denied",
            )
        })
        .chain([pending("open.md", PendingKind::Protected, "")])
        .collect();

    let report = render("family", &shown, NOW, Theme::dark(false));

    for expected in [
        "Sync status of family (protocol 2)",
        "running (pid 4242)",
        "Last check    5 min ago",
        "Last publish  just now",
        "Last apply    never",
        "2 revisions to publish",
        "Not syncing   12 paths",
        "notes/00.md  cannot be read: denied",
        "and 2 more",
        "Protected     1 path",
        "open.md",
        "1 conflict review them with `brain sync conflicts -w family`",
        "big.bin 2.0 MB of 4.0 MB",
    ] {
        assert!(
            report.contains(expected),
            "missing {expected:?} in\n{report}"
        );
    }
    assert!(!report.contains("notes/10.md"), "{report}");
}

#[test]
fn the_store_s_own_documents_are_not_counted_as_files() {
    let control = [
        upload("heads/s.json", 300),
        upload("logs/s/1-1.a.jsonl", 900),
    ];
    assert_eq!(phase_text(&Phase::Publishing, &control, NOW), "uploading");
}

#[test]
fn sizes_and_ages_read_naturally() {
    assert_eq!(size(512), "512 B");
    assert_eq!(size(1_536), "1.5 KB");
    assert_eq!(ago(None, NOW), "never");
    assert_eq!(ago(Some(NOW - 90_000), NOW), "90 s ago");
    assert_eq!(ago(Some(NOW - 3 * 86_400_000), NOW), "3 days ago");
    assert_eq!(count(1, "file"), "1 file");
    assert_eq!(count(0, "file"), "0 files");
}

#[test]
fn protected_paths_list_their_owners() {
    let mut shown = status(Phase::Idle);
    let rel = |path: &str| brain_sync::RelPath::new(path).expect("a path");
    shown.leases = vec![
        (rel("b.md"), brain_sync::lease::LeaseOwner::Manual),
        (
            rel("notes/a.md"),
            brain_sync::lease::LeaseOwner::Process {
                pid: 7,
                started: "x".to_owned(),
            },
        ),
    ];
    shown.pending = vec![
        pending("c.md", PendingKind::Protected, ""),
        pending("notes/a.md", PendingKind::Protected, ""),
    ];

    let report = render("family", &shown, NOW, Theme::dark(false));

    for expected in [
        "Protected     3 paths",
        "    b.md  protected by hand\n",
        "    c.md  protection ended; its change applies on the next pass\n",
        "    notes/a.md  open in an editor (pid 7) · a change waits\n",
        "Not syncing   nothing",
    ] {
        assert!(
            report.contains(expected),
            "missing {expected:?} in\n{report}"
        );
    }
}

#[test]
fn a_migration_report_adds_its_row_after_the_phase() {
    let migration = crate::sync::v2::migrate::report::Report {
        mode: "genesis".to_owned(),
        started_ms: Some(NOW - 60_000),
        files: 3,
        ..crate::sync::v2::migrate::report::Report::default()
    };
    let shown = status(Phase::Publishing);
    let text = render_with("family", &shown, Some(&migration), NOW, Theme::dark(false));
    let phase = text.find("Phase").expect("a phase row");
    let row = text.find("Migration").expect("a migration row");
    assert!(phase < row, "{text}");
    assert!(
        text.contains("building the new store: 0 of 3 files in place"),
        "{text}"
    );
    assert!(!render("family", &shown, NOW, Theme::dark(false)).contains("Migration"));
}

#[test]
fn legacy_conflict_copies_are_counted_under_the_migration_row() {
    use crate::sync::v2::migrate::legacy_copies::{Kept, Tidied};
    use crate::sync::v2::migrate::report::Report;
    let migration = Report {
        mode: "genesis".to_owned(),
        started_ms: Some(NOW - 60_000),
        legacy_copies: Some(Tidied {
            removed: 2,
            kept: std::collections::BTreeMap::from([(
                "notes/a (conflict mac-b 2026-10-01).md".to_owned(),
                Kept::Differs,
            )]),
        }),
        ..Report::default()
    };
    let text = render_with(
        "family",
        &status(Phase::Publishing),
        Some(&migration),
        NOW,
        Theme::dark(false),
    );
    let row = text.find("Migration").expect("a migration row");
    let copies = text
        .find("    legacy conflict copies: 2 removed as identical, 1 kept as files")
        .expect("the copies line");
    assert!(row < copies, "{text}");
    assert!(!text.contains("notes/a"), "counts only: {text}");
}

#[test]
fn a_join_that_found_differences_points_at_the_conflicts() {
    use crate::sync::v2::migrate::report::{Joined, Report};
    let migration = Report {
        mode: "join".to_owned(),
        started_ms: Some(NOW - 60_000),
        finished_ms: Some(NOW - 30_000),
        join: Some(Joined {
            adopted: 9,
            differing: std::collections::BTreeMap::from([(
                "notes/a.md".to_owned(),
                "remote".to_owned(),
            )]),
            ..Joined::default()
        }),
        ..Report::default()
    };
    let text = render_with(
        "family",
        &status(Phase::Idle),
        Some(&migration),
        NOW,
        Theme::dark(false),
    );
    let row = text.find("Migration").expect("a migration row");
    let hint = text
        .find("review them with `brain sync conflicts -w family`")
        .expect("a hint");
    assert!(row < hint, "{text}");
    assert!(
        text.contains("joined the store 30 s ago: 9 adopted, 0 installed, 0 published as new, 1 differing (0 newer here, 1 newer in the store)"),
        "{text}"
    );
}
