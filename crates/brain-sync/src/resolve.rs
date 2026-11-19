//! Resolve (design 4.5, plan unit M1.6): for each dirty file, pick the
//! winner. When its value is already on disk, the shown set gains every
//! candidate with that value and the target is clean. Otherwise it becomes a
//! plan for materialize. A target the capture policy skips (its path, its
//! winner's size, or the size of the file on disk) is cleared without
//! writing.

use std::path::Path;

use crate::capture::{Observed, Policy, observe};
use crate::ledger::Ledger;
use crate::model::{RelPath, Target, Value};
use crate::register::{Candidate, winner};

/// A file whose winner differs from what is on disk.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub path: RelPath,
    pub winner: Candidate,
    /// The winner's modification time, for a blob.
    pub mtime_ms: Option<i64>,
}

/// Resolves every dirty file target. Other target kinds stay dirty for the
/// table adapters of M3.
pub(crate) fn plans(
    ledger: &mut Ledger,
    root: &Path,
    policy: &Policy,
) -> anyhow::Result<Vec<Plan>> {
    let mut out = Vec::new();
    for target in ledger.dirty()? {
        let Target::File(path) = &target else {
            continue;
        };
        let candidates = ledger.candidates(&target)?;
        let Some(best) = winner(&candidates).cloned() else {
            ledger.clear_dirty(&target)?;
            continue;
        };
        if skipped(policy, root, path, &best.value) {
            ledger.clear_dirty(&target)?;
            continue;
        }
        if already_on_disk(ledger.disk(&target)?, &best.value, root, path) {
            ledger.show(&target, &best.value)?;
            continue;
        }
        out.push(Plan {
            path: path.clone(),
            mtime_ms: ledger.mutation_mtime(&target, best.rev)?,
            winner: best,
        });
    }
    Ok(out)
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
