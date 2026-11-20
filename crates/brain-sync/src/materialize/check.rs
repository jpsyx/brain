//! Step 2 of an install (plan unit M2.4): revalidate the plan's path
//! against the index before its blob is fetched or installed.

use std::fs;

use super::cases;
use crate::capture::{Observed, Stat, observe};
use crate::engine::Ctx;
use crate::ledger::PendingKind;
use crate::model::{Digest, RelPath, Value};
use crate::resolve::Plan;

/// True when a staged copy of the blob exists.
pub(super) fn staged(ctx: &Ctx<'_>, digest: &Digest) -> anyhow::Result<bool> {
    Ok(ctx.ledger.blob(*digest)?.is_some_and(|blob| blob.staged)
        && fs::metadata(ctx.paths.staged(digest)).is_ok_and(|meta| meta.is_file()))
}

/// What to do with one plan before its blob is fetched.
pub(super) enum Check {
    /// The path is as capture last saw it. `present` when a file is there.
    Install { present: bool },
    /// The path changed since capture last saw it: capture it first.
    Hint,
    /// The path changed, but capture already reports it cannot read it.
    Wait,
    Problem {
        path: String,
        kind: PendingKind,
        detail: String,
    },
}

/// Revalidates the plan's path against the index, without following a
/// link: absent with no entry, or a regular file whose stat matches its
/// entry. For a deletion, a directory or a blocked path counts as absent.
/// While the delete guard holds (`held`), an absent path with an entry is a
/// held deletion, not a change for capture: the winner is newer than that
/// unconfirmed absence and is installed over it.
pub(super) fn check(
    ctx: &Ctx<'_>,
    plan: &Plan,
    held: bool,
    names: &mut cases::Listings,
) -> anyhow::Result<Check> {
    let root = &ctx.paths.root;
    let path = &plan.path;
    let problem = |at: &str, kind, detail: String| {
        Ok(Check::Problem {
            path: at.to_owned(),
            kind,
            detail,
        })
    };
    let deleting = plan.winner.value == Value::Deleted;
    let seen = observe(root, path);
    let present = match seen {
        Observed::File(meta) => Some(meta),
        Observed::Absent => None,
        Observed::Dir | Observed::Blocked { .. } if deleting => None,
        Observed::Dir => {
            return problem(
                path.as_str(),
                PendingKind::Unsupported,
                "a directory is where this file goes".to_owned(),
            );
        }
        Observed::Blocked { at } => {
            return problem(
                path.as_str(),
                PendingKind::Unsupported,
                format!("{at} is a file, not a directory"),
            );
        }
        Observed::Unsupported { at, detail } => {
            return problem(at.as_str(), PendingKind::Unsupported, detail);
        }
        Observed::Unreadable(detail) => {
            return problem(path.as_str(), PendingKind::Unreadable, detail);
        }
    };
    if let Some(other) = names.alias(root, path) {
        return problem(
            path.as_str(),
            PendingKind::Unsupported,
            format!("{other} in the same directory differs from it only by case"),
        );
    }
    let entry = ctx.ledger.entry(path)?;
    Ok(match (present, entry) {
        (None, None) => Check::Install { present: false },
        (None, Some(_)) if held => Check::Install { present: false },
        (Some(meta), Some(entry)) if Stat::of(&meta).matches(&entry) => {
            Check::Install { present: true }
        }
        (Some(_), _) if unreadable(ctx, path)? => Check::Wait,
        _ => Check::Hint,
    })
}

/// True when capture reports the path as unreadable or unsupported.
fn unreadable(ctx: &Ctx<'_>, path: &RelPath) -> anyhow::Result<bool> {
    Ok(ctx
        .ledger
        .pending_at(path.as_str())?
        .iter()
        .any(|kind| matches!(kind, PendingKind::Unreadable | PendingKind::Unsupported)))
}
