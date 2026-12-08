use std::collections::BTreeMap;

use super::*;
use crate::theme::Theme;

const NOW: i64 = 1_763_500_000_000;

fn running() -> Report {
    Report {
        mode: "genesis".to_owned(),
        started_ms: Some(NOW - 180_000),
        files: 120,
        bytes: 4_096,
        in_store: Count {
            files: 80,
            bytes: 2_048,
        },
        copied_by_hash: Count {
            files: 70,
            bytes: 1_800,
        },
        copied_by_time: Count {
            files: 8,
            bytes: 200,
        },
        uploaded: Count {
            files: 2,
            bytes: 48,
        },
        pending: BTreeMap::from([("changing".to_owned(), 1)]),
        legacy_listed: Some(119),
        ..Report::default()
    }
}

#[test]
fn a_running_migration_shows_its_progress() {
    let text = line(&running(), NOW, Theme::dark(false));
    assert_eq!(
        text,
        "building the new store: 80 of 120 files in place (78 copied, 2 uploaded), 1 not syncing, started 3 min ago"
    );
    assert_eq!(hint(&running(), "family", Theme::dark(false)), None);
}

#[test]
fn a_finished_migration_shows_a_summary() {
    let done = Report {
        finished_ms: Some(NOW - 7_200_000),
        in_store: Count {
            files: 120,
            bytes: 4_096,
        },
        pending: BTreeMap::new(),
        ..running()
    };
    let text = line(&done, NOW, Theme::dark(false));
    assert_eq!(
        text,
        "store built 2 h ago: 78 files copied server-side (70 by hash, 8 by time), 2 uploaded (48 B)"
    );
}

#[test]
fn a_report_is_written_and_read_back() {
    let dir = tempfile::tempdir().expect("a state directory");
    assert_eq!(read(dir.path()).expect("no report yet"), None);
    write(dir.path(), &running()).expect("written");
    assert_eq!(read(dir.path()).expect("read"), Some(running()));
    let text = std::fs::read_to_string(dir.path().join(FILE)).expect("the file");
    assert!(text.contains("\"copied_by_hash\""), "{text}");
    assert!(!text.contains("\"join\""), "a genesis has no join: {text}");
}

fn joining(differing: &[(&str, &str)], local_rows: u64) -> Report {
    Report {
        mode: "join".to_owned(),
        started_ms: Some(NOW - 180_000),
        join: Some(Joined {
            adopted: 40,
            installed: 2,
            published: 1,
            differing: differing
                .iter()
                .map(|(path, newer)| ((*path).to_owned(), (*newer).to_owned()))
                .collect(),
            local_rows,
        }),
        ..Report::default()
    }
}

#[test]
fn a_running_join_shows_what_it_found() {
    let text = line(&joining(&[], 0), NOW, Theme::dark(false));
    assert_eq!(
        text,
        "joining the store: 40 adopted, 2 installed, 1 published as new, 0 differing, started 3 min ago"
    );
    assert_eq!(hint(&joining(&[], 0), "family", Theme::dark(false)), None);
}

#[test]
fn a_finished_join_with_differences_points_at_the_conflicts() {
    let done = Report {
        finished_ms: Some(NOW - 7_200_000),
        ..joining(
            &[
                ("notes/a.md", "local"),
                ("notes/b.md", "remote"),
                ("tasks/tasks.csv", "remote"),
            ],
            2,
        )
    };
    let text = line(&done, NOW, Theme::dark(false));
    assert_eq!(
        text,
        "joined the store 2 h ago: 40 adopted, 2 installed, 1 published as new, 3 differing (1 newer here, 2 newer in the store), 2 task rows only here"
    );
    assert_eq!(
        hint(&done, "family", Theme::dark(false)).as_deref(),
        Some("both versions are kept; review them with `brain sync conflicts -w family`")
    );
}

#[test]
fn a_join_report_keeps_each_differing_path_and_its_newer_side() {
    let dir = tempfile::tempdir().expect("a state directory");
    let report = joining(&[("notes/a.md", "local")], 1);
    write(dir.path(), &report).expect("written");
    assert_eq!(read(dir.path()).expect("read"), Some(report));
    let text = std::fs::read_to_string(dir.path().join(FILE)).expect("the file");
    assert!(text.contains("\"notes/a.md\": \"local\""), "{text}");
    assert!(text.contains("\"local_rows\": 1"), "{text}");
}

#[test]
fn kept_legacy_copies_are_listed_in_the_file_and_counted_in_status() {
    use crate::sync::v2::migrate::legacy_copies::{Kept, Tidied};
    let report = Report {
        legacy_copies: Some(Tidied {
            removed: 3,
            kept: BTreeMap::from([
                (
                    "notes/a (conflict mac-b 2026-10-01).md".to_owned(),
                    Kept::Differs,
                ),
                ("notes/b.md.__brainconflict__1".to_owned(), Kept::NoOriginal),
            ]),
        }),
        ..running()
    };
    let dir = tempfile::tempdir().expect("a state directory");
    write(dir.path(), &report).expect("written");
    assert_eq!(read(dir.path()).expect("read"), Some(report.clone()));
    let text = std::fs::read_to_string(dir.path().join(FILE)).expect("the file");
    assert!(
        text.contains("\"notes/a (conflict mac-b 2026-10-01).md\": \"differs\""),
        "{text}"
    );

    let shown = copies(&report, Theme::dark(false)).expect("a line");
    assert_eq!(
        shown,
        "legacy conflict copies: 3 removed as identical, 2 kept as files (listed in migration-report.json)"
    );
    assert!(!shown.contains("notes/"), "counts only: {shown}");
    let only_removed = Report {
        legacy_copies: Some(Tidied {
            removed: 1,
            kept: BTreeMap::new(),
        }),
        ..running()
    };
    assert_eq!(
        copies(&only_removed, Theme::dark(false)).as_deref(),
        Some("legacy conflict copies: 1 removed as identical")
    );
    let none_found = Report {
        legacy_copies: Some(Tidied::default()),
        ..running()
    };
    assert_eq!(copies(&none_found, Theme::dark(false)), None);
    assert_eq!(copies(&running(), Theme::dark(false)), None);
    let plain = serde_json::to_string(&running()).expect("JSON");
    assert!(!plain.contains("legacy_copies"), "{plain}");
}

#[test]
fn a_join_report_is_made_from_the_engine_view() {
    use brain_sync::join::{JoinProgress, JoinState, Newer};
    let progress = JoinProgress {
        state: JoinState::Done,
        started_ms: Some(NOW - 60_000),
        finished_ms: Some(NOW),
        adopted: 3,
        installed: 1,
        published: 2,
        differing: BTreeMap::from([("x.md".to_owned(), Newer::Remote)]),
        local_rows: 4,
    };
    let report = Report::of_join(&progress);
    assert_eq!(report.mode, "join");
    assert_eq!(report.finished_ms, Some(NOW));
    let joined = report.join.expect("a join");
    assert_eq!(
        (joined.adopted, joined.installed, joined.published),
        (3, 1, 2)
    );
    assert_eq!(joined.differing["x.md"], "remote");
    assert_eq!(joined.local_rows, 4);
    let running = Report::of_join(&JoinProgress {
        state: JoinState::Running,
        ..progress
    });
    assert_eq!(running.finished_ms, None, "set only once done");
}
