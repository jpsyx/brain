//! Pure register rules (plan contract 5.3): which candidate wins a target,
//! whether a target is in conflict, and the edit time a new mutation carries.

use crate::model::{ReplicaId, RevisionId, Value};

/// A mutation on one target that no other known mutation on it has observed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub rev: RevisionId,
    pub replica: ReplicaId,
    pub at: i64,
    pub value: Value,
}

/// The candidate with the greatest `(at, replica, rev)`.
#[must_use]
pub fn winner(candidates: &[Candidate]) -> Option<&Candidate> {
    candidates
        .iter()
        .max_by_key(|candidate| (candidate.at, candidate.replica, candidate.rev))
}

/// True when the candidates hold two or more distinct values.
#[must_use]
pub fn conflicted(candidates: &[Candidate]) -> bool {
    candidates
        .split_first()
        .is_some_and(|(first, rest)| rest.iter().any(|other| other.value != first.value))
}

/// The edit time of a new mutation.
///
/// `min(edit_ms, now_ms)`, raised to one past the newest observed edit when it
/// is not already later. The lower bound wins when the two bounds cross, so a
/// mutation always sorts after what it observed.
#[must_use]
pub fn clamp_at(edit_ms: i64, newest_observed_at: Option<i64>, now_ms: i64) -> i64 {
    let capped = if edit_ms < now_ms { edit_ms } else { now_ms };
    match newest_observed_at {
        Some(observed) if capped <= observed => observed.saturating_add(1),
        _ => capped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Digest;
    use crate::testing::replica;

    fn rev(byte: u8) -> RevisionId {
        RevisionId(Digest([byte; 32]))
    }

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn candidate(rev_byte: u8, replica_n: u8, at: i64, value: Value) -> Candidate {
        Candidate {
            rev: rev(rev_byte),
            replica: replica(replica_n),
            at,
            value,
        }
    }

    #[test]
    fn winner_is_the_greatest_at_then_replica_then_revision() {
        assert_eq!(winner(&[]), None);

        let by_at = [
            candidate(9, 9, 10, text("old")),
            candidate(1, 1, 20, text("new")),
        ];
        assert_eq!(winner(&by_at), Some(&by_at[1]));

        let by_replica = [
            candidate(9, 1, 20, text("low")),
            candidate(1, 2, 20, text("high")),
        ];
        assert_eq!(winner(&by_replica), Some(&by_replica[1]));

        let by_rev = [
            candidate(2, 2, 20, text("low")),
            candidate(3, 2, 20, text("high")),
            candidate(1, 2, 20, text("lowest")),
        ];
        assert_eq!(winner(&by_rev), Some(&by_rev[1]));
    }

    #[test]
    fn equal_values_are_not_a_conflict() {
        assert!(!conflicted(&[]));
        assert!(!conflicted(&[candidate(1, 1, 10, text("same"))]));
        let same = [
            candidate(1, 1, 10, text("same")),
            candidate(2, 2, 20, text("same")),
        ];
        assert!(!conflicted(&same));
    }

    #[test]
    fn different_values_are_a_conflict() {
        let differ = [
            candidate(1, 1, 10, text("one")),
            candidate(2, 2, 20, text("one")),
            candidate(3, 3, 30, Value::Deleted),
        ];
        assert!(conflicted(&differ));
    }

    #[test]
    fn clamp_at_follows_the_table() {
        let cases = [
            (100, None, 200, 100),
            (300, None, 200, 200),
            (100, Some(150), 200, 151),
            (100, Some(250), 200, 251),
            (180, Some(150), 200, 180),
        ];
        for (edit, observed, now, expected) in cases {
            assert_eq!(
                clamp_at(edit, observed, now),
                expected,
                "edit {edit}, observed {observed:?}, now {now}"
            );
        }
    }
}
