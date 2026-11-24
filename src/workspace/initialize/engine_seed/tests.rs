use brain_sync::TransferProgress;
use brain_sync::client::{Phase, Status};
use brain_sync::ledger::{PendingKind, PendingRow};

use super::ready;

fn contacted(phase: Phase) -> Status {
    Status {
        prepared: true,
        phase,
        last_check_ms: Some(1),
        ..Status::unprepared(None)
    }
}

fn transfer(upload: bool) -> TransferProgress {
    TransferProgress {
        upload,
        label: "notes/a.md".to_owned(),
        bytes: 1,
        total: Some(2),
    }
}

fn pending(kind: PendingKind) -> PendingRow {
    PendingRow {
        path: "notes/a.md".to_owned(),
        kind,
        detail: String::new(),
        since: 1,
    }
}

#[test]
fn a_root_bound_to_the_engine_is_seeded_only_after_first_contact_and_installs() {
    let rows: [(&str, Option<Status>, bool); 10] = [
        ("no ledger", None, false),
        ("unprepared", Some(Status::unprepared(None)), false),
        (
            "never checked",
            Some(Status {
                last_check_ms: None,
                ..contacted(Phase::Idle)
            }),
            false,
        ),
        ("checked, idle", Some(contacted(Phase::Idle)), true),
        ("checked, stopped", Some(contacted(Phase::Stopped)), true),
        ("still applying", Some(contacted(Phase::Applying)), false),
        (
            "still discovering",
            Some(contacted(Phase::Discovering)),
            false,
        ),
        (
            "a download runs",
            Some(Status {
                transfers: vec![transfer(false)],
                ..contacted(Phase::Idle)
            }),
            false,
        ),
        (
            "an object is missing",
            Some(Status {
                pending: vec![pending(PendingKind::MissingObject)],
                ..contacted(Phase::Idle)
            }),
            false,
        ),
        (
            "an upload and a local problem do not hold it",
            Some(Status {
                transfers: vec![transfer(true)],
                pending: vec![pending(PendingKind::Unreadable)],
                ..contacted(Phase::Idle)
            }),
            true,
        ),
    ];
    for (name, status, expected) in rows {
        assert_eq!(ready(status.as_ref()), expected, "{name}");
    }
}
