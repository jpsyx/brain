//! Resolve (design 4.5, plan unit M1.6): for each dirty file, pick the
//! winner. When its value is already on disk, the shown set gains every
//! candidate with that value and the target is clean. Otherwise it becomes a
//! plan for materialize.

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
pub(crate) fn plans(ledger: &mut Ledger) -> anyhow::Result<Vec<Plan>> {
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
        // A file the ledger never saw on disk is as good as deleted.
        if ledger.disk(&target)?.unwrap_or(Value::Deleted) == best.value {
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
