//! Conflicts for the unit tests of this module.

use brain_sync::{Candidate, Conflict, Digest, RelPath, ReplicaId, RevisionId, Target, Value};

pub(crate) const OWN: ReplicaId = ReplicaId(uuid::Uuid::from_u128(
    0x1111_1111_1111_4111_8111_1111_1111_1111,
));
pub(crate) const OTHER: ReplicaId = ReplicaId(uuid::Uuid::from_u128(
    0x2222_2222_2222_4222_8222_2222_2222_2222,
));

pub(crate) fn path(text: &str) -> RelPath {
    RelPath::new(text).expect("a path")
}

pub(crate) fn revision(byte: u8) -> RevisionId {
    RevisionId(Digest([byte; 32]))
}

pub(crate) fn candidate(byte: u8, replica: ReplicaId, at: i64, value: Value) -> Candidate {
    Candidate {
        rev: revision(byte),
        replica,
        at,
        value,
    }
}

pub(crate) fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

pub(crate) fn blob(len: u64) -> Value {
    Value::Blob {
        sha256: Digest([9; 32]),
        len,
    }
}

/// A file conflict with `losers` losing versions (revisions 0x11, 0x12, …).
pub(crate) fn file(name: &str, losers: u8) -> Conflict {
    Conflict {
        target: Target::File(path(name)),
        winner: candidate(0xaa, OTHER, 2_000, blob(2_048)),
        losers: (0..losers)
            .map(|n| candidate(0x11 + n, OWN, 1_000 - i64::from(n), blob(10)))
            .collect(),
        field_candidates: Vec::new(),
    }
}

/// A conflict on the `priority` field of task row `r1`.
pub(crate) fn field() -> Conflict {
    Conflict {
        target: Target::Field {
            table: path("tasks/tasks.csv"),
            row: "r1".to_owned(),
            field: "priority".to_owned(),
        },
        winner: candidate(0xbb, OWN, 2_000, text("p3")),
        losers: vec![candidate(0xcc, OTHER, 1_000, text("p1"))],
        field_candidates: Vec::new(),
    }
}

/// A conflict on task row `r1` itself.
pub(crate) fn row() -> Conflict {
    Conflict {
        target: Target::Row {
            table: path("tasks/tasks.csv"),
            row: "r1".to_owned(),
        },
        winner: candidate(0xdd, OWN, 2_000, Value::Present),
        losers: vec![candidate(0xee, OTHER, 1_000, Value::Deleted)],
        field_candidates: vec![revision(0x41), revision(0x42)],
    }
}

/// A conflict on the `title` key of a project's metadata.
pub(crate) fn meta() -> Conflict {
    Conflict {
        target: Target::Meta {
            path: path("projects/a/.METADATA.json"),
            key: "title".to_owned(),
        },
        winner: candidate(0x31, OTHER, 2_000, text("\"New\"")),
        losers: vec![candidate(0x32, OWN, 1_000, Value::Deleted)],
        field_candidates: Vec::new(),
    }
}
