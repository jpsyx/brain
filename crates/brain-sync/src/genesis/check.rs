//! Checking a server-side copy before its blob counts as remote (plan unit
//! M6.2, unit review). A legacy file can change between its listing and
//! its copy, which would leave other bytes under the blob's SHA-256 key.

use crate::ledger::LegacyObject;
use crate::remote::RemoteEntry;

/// What the copied object at the destination shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look {
    Good,
    Bad,
    /// Its size is right and no SHA-1 can be compared (a remote without
    /// hashes, or a blob without one): the source must be checked.
    AskSource,
}

/// Judges the object a copy wrote, `dest`, against the blob's `len` and its
/// SHA-1 in lowercase hex, `ours`.
pub(super) fn destination(dest: Option<&RemoteEntry>, len: u64, ours: Option<&str>) -> Look {
    let Some(dest) = dest else {
        return Look::Bad;
    };
    if dest.size != len {
        return Look::Bad;
    }
    match (dest.sha1.as_deref(), ours) {
        (Some(theirs), Some(ours)) if theirs.eq_ignore_ascii_case(ours) => Look::Good,
        (Some(_), Some(_)) => Look::Bad,
        _ => Look::AskSource,
    }
}

/// True when the legacy file, stated after the copy as `now`, is still the
/// one the listing showed: same size, same modification time, same SHA-1.
pub(super) fn unchanged(now: Option<&RemoteEntry>, listed: &LegacyObject) -> bool {
    let lower = |sha1: Option<&str>| sha1.map(str::to_ascii_lowercase);
    now.is_some_and(|now| {
        now.size == listed.size
            && now.mod_time_ms == listed.mod_time_ms
            && lower(now.sha1.as_deref()) == lower(listed.sha1.as_deref())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(size: u64, mod_time_ms: i64, sha1: Option<&str>) -> RemoteEntry {
        RemoteEntry {
            key: "k".to_owned(),
            size,
            mod_time_ms,
            sha1: sha1.map(str::to_owned),
        }
    }

    #[test]
    fn a_destination_is_judged_by_size_then_sha1() {
        assert_eq!(destination(None, 3, Some("ab")), Look::Bad);
        assert_eq!(
            destination(Some(&entry(4, 0, Some("ab"))), 3, Some("ab")),
            Look::Bad
        );
        assert_eq!(
            destination(Some(&entry(3, 0, Some("AB"))), 3, Some("ab")),
            Look::Good
        );
        assert_eq!(
            destination(Some(&entry(3, 0, Some("cd"))), 3, Some("ab")),
            Look::Bad
        );
        assert_eq!(
            destination(Some(&entry(3, 0, None)), 3, Some("ab")),
            Look::AskSource
        );
        assert_eq!(
            destination(Some(&entry(3, 0, Some("ab"))), 3, None),
            Look::AskSource
        );
    }

    #[test]
    fn a_source_must_still_be_what_the_listing_showed() {
        let listed = LegacyObject {
            size: 3,
            sha1: Some("ab".to_owned()),
            mod_time_ms: 50,
        };
        assert!(unchanged(Some(&entry(3, 50, Some("AB"))), &listed));
        assert!(!unchanged(None, &listed));
        assert!(!unchanged(Some(&entry(4, 50, Some("ab"))), &listed));
        assert!(!unchanged(Some(&entry(3, 51, Some("ab"))), &listed));
        assert!(!unchanged(Some(&entry(3, 50, Some("cd"))), &listed));
        assert!(!unchanged(Some(&entry(3, 50, None)), &listed));
        let unhashed = LegacyObject {
            sha1: None,
            ..listed
        };
        assert!(unchanged(Some(&entry(3, 50, None)), &unhashed));
    }
}
