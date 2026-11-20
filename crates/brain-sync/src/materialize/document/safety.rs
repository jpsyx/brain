//! Where a document write may go (unit review of M3.2): the same path
//! checks a file install makes. A write never follows a symbolic link, never
//! passes a file where a directory should be, never replaces a directory or
//! special file, never creates a name that differs from another only by
//! case, and waits while capture cannot read the path or an ancestor.

use crate::capture::{Observed, observe};
use crate::engine::Ctx;
use crate::ledger::PendingKind;
use crate::materialize::cases::Listings;
use crate::model::RelPath;

/// Why a document cannot be written now.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unsafe {
    /// A problem to report at `path`.
    Problem {
        path: String,
        kind: PendingKind,
        detail: String,
    },
    /// Capture already reports the path or an ancestor: wait for it.
    Wait,
}

/// `None` when `doc` may be written: a regular file or nothing is there,
/// reached through directories only. `failed`: the last write of `doc`
/// failed and recorded the `unreadable` row at its path, which is then no
/// reason to wait (M3 review): the write is tried again.
pub(super) fn check(ctx: &Ctx<'_>, doc: &RelPath, failed: bool) -> anyhow::Result<Option<Unsafe>> {
    if let Some(problem) = observed(ctx, doc) {
        return Ok(Some(problem));
    }
    for path in std::iter::once(doc.as_str()).chain(ancestors(doc.as_str())) {
        let ours = failed && path == doc.as_str();
        let kinds = ctx.ledger.pending_at(path)?;
        let wait = kinds.iter().any(|kind| match kind {
            PendingKind::Unsupported => true,
            PendingKind::Unreadable => !ours,
            _ => false,
        });
        if wait {
            return Ok(Some(Unsafe::Wait));
        }
    }
    Ok(None)
}

/// What a walk down `doc` finds in the way, if anything. Run again inside
/// the adapter's lock, where only the file system is looked at.
pub(super) fn observed(ctx: &Ctx<'_>, doc: &RelPath) -> Option<Unsafe> {
    let root = &ctx.paths.root;
    let problem = |path: String, kind, detail: String| Some(Unsafe::Problem { path, kind, detail });
    match observe(root, doc) {
        Observed::File(_) | Observed::Absent => {}
        Observed::Dir => {
            return problem(
                doc.to_string(),
                PendingKind::Unsupported,
                "a directory is where this table goes".to_owned(),
            );
        }
        Observed::Blocked { at } => {
            return problem(
                doc.to_string(),
                PendingKind::Unsupported,
                format!("{at} is a file, not a directory"),
            );
        }
        Observed::Unsupported { at, detail } => {
            return problem(at.to_string(), PendingKind::Unsupported, detail);
        }
        Observed::Unreadable(detail) => {
            return problem(doc.to_string(), PendingKind::Unreadable, detail);
        }
    }
    Listings::default().alias(root, doc).and_then(|other| {
        problem(
            doc.to_string(),
            PendingKind::Unsupported,
            format!("{other} in the same directory differs from it only by case"),
        )
    })
}

/// `a/b/c` gives `a/b`, then `a`.
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/')
        .map(|(index, _)| &path[..index])
        .rev()
}

#[cfg(test)]
mod tests {
    use super::ancestors;

    #[test]
    fn ancestors_run_from_the_parent_up() {
        assert_eq!(ancestors("a/b/c").collect::<Vec<_>>(), ["a/b", "a"]);
        assert!(ancestors("a").next().is_none());
    }
}
