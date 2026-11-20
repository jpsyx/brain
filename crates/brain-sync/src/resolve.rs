//! Resolve (design 4.5, plan unit M1.6): for a dirty file, pick the
//! winner. Materialize decides which dirty files to resolve and when (see
//! its `queue`). When its value is already on disk, the shown set gains every
//! candidate with that value and the target is clean. Otherwise it becomes a
//! plan for materialize. A target the capture policy skips (its path, its
//! winner's size, or the size of the file on disk) is cleared without
//! writing. A target resolved without an install drops the rows only an
//! install would have cleared; capture's own rows are settled by its next
//! pass.
//!
//! A document (M3.2) is resolved as a whole: it needs a write when the cells
//! its candidates want differ from its cells on disk, apart from fills no
//! candidate knows (`table::agrees`). When they agree, its dirty targets
//! show what disk holds and are clean.

use std::path::Path;

use crate::capture::{CAPTURE_KINDS, Observed, Policy, observe};
use crate::ledger::{Ledger, PendingKind};
use crate::model::{RelPath, Target, Value};
use crate::register::{Candidate, winner};
use crate::table::{agrees, desired, on_disk};

/// The rows only materialize writes and only an install clears.
const INSTALL_ONLY: [PendingKind; 3] = [
    PendingKind::MissingObject,
    PendingKind::NoExchange,
    PendingKind::Protected,
];

/// A file whose winner differs from what is on disk.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub path: RelPath,
    pub winner: Candidate,
    /// The winner's modification time, for a blob.
    pub mtime_ms: Option<i64>,
}

/// True when the document at `doc` needs a guarded write. When it does
/// not, its dirty targets are settled.
pub(crate) fn document(ledger: &mut Ledger, doc: &RelPath) -> anyhow::Result<bool> {
    let candidates = ledger.doc_candidates(doc)?;
    if !agrees(
        &desired(&candidates),
        &on_disk(&ledger.doc_disk(doc)?),
        &candidates,
    ) {
        return Ok(true);
    }
    ledger.settle_document(doc)?;
    Ok(false)
}

/// Resolves one file target. `None` when it needs no install: it has no
/// winner, its winner is already on disk, or the policy skips it; each of
/// these clears its dirty mark. Documents are resolved by [`document`].
pub(crate) fn one(
    ledger: &mut Ledger,
    root: &Path,
    policy: &Policy,
    path: &RelPath,
) -> anyhow::Result<Option<Plan>> {
    let target = Target::File(path.clone());
    let candidates = ledger.candidates(&target)?;
    let Some(best) = winner(&candidates).cloned() else {
        ledger.clear_dirty(&target)?;
        ledger.clear_pending(path.as_str(), &INSTALL_ONLY)?;
        return Ok(None);
    };
    if skipped(policy, root, path, &best.value) {
        ledger.clear_dirty(&target)?;
        // Capture never looks at a skipped path again, so none of its rows
        // would clear either.
        ledger.clear_pending(path.as_str(), &INSTALL_ONLY)?;
        ledger.clear_pending(path.as_str(), &CAPTURE_KINDS)?;
        return Ok(None);
    }
    if already_on_disk(ledger.disk(&target)?, &best.value, root, path) {
        ledger.show(&target, &best.value)?;
        ledger.clear_pending(path.as_str(), &INSTALL_ONLY)?;
        return Ok(None);
    }
    Ok(Some(Plan {
        path: path.clone(),
        mtime_ms: ledger.mutation_mtime(&target, best.rev)?,
        winner: best,
    }))
}

/// True when `winner` is what the disk holds. A path the ledger has no disk
/// value for holds a deletion only while nothing is there: a file found
/// there is a local edit capture has not recorded yet, never a copy that
/// saw the deletion.
fn already_on_disk(disk: Option<Value>, winner: &Value, root: &Path, path: &RelPath) -> bool {
    disk.map_or_else(
        || {
            *winner == Value::Deleted
                && matches!(
                    observe(root, path),
                    Observed::Absent | Observed::Dir | Observed::Blocked { .. }
                )
        },
        |disk| disk == *winner,
    )
}

/// True when the policy leaves the target alone: its path is skipped, the
/// winner is over `max_size`, or the file on disk is.
fn skipped(policy: &Policy, root: &Path, path: &RelPath, winner: &Value) -> bool {
    if policy.skips(path, false) {
        return true;
    }
    if !policy.limits_size() {
        return false;
    }
    if let Value::Blob { len, .. } = winner {
        if policy.too_large(*len) {
            return true;
        }
    }
    matches!(observe(root, path), Observed::File(meta) if policy.too_large(meta.len()))
}
