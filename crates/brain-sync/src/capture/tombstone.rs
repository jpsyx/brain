//! Unknown is not empty (design 4.5, plan unit M2.2): a root capture cannot
//! list emits no tombstones, and a pass that would tombstone too much of the
//! workspace holds its tombstones back until a step confirms them.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::path::Observed;
use crate::engine::Ctx;
use crate::ledger::{Ledger, PendingKind};
use crate::model::{RelPath, Target, Value};

/// A pass that tombstones this many entities or fewer is never held back
/// (C17).
const ALWAYS_ALLOWED: usize = 10;

/// The path of the workspace-wide pending rows capture owns.
pub(crate) const WHOLE: &str = ".";

/// How one capture pass treats its tombstones.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DeleteGuard {
    pub max_percent: u8,
    /// The step confirmed deletions: nothing is held back.
    pub confirmed: bool,
}

/// The guard as one pass applies it, with the live count taken before the
/// pass.
#[derive(Debug)]
pub(crate) struct Limit {
    max_percent: u8,
    /// `None` when the pass cannot be held back: it was confirmed, or it
    /// looks at too few missing paths to delete more than ten.
    live: Option<usize>,
}

impl DeleteGuard {
    /// Counts the live files when this pass could need them.
    pub fn limit(
        self,
        ctx: &Ctx<'_>,
        observed: &BTreeMap<RelPath, Observed>,
    ) -> anyhow::Result<Limit> {
        let missing = observed.values().filter(|seen| seen.is_gone()).count();
        let live = if self.confirmed || missing <= ALWAYS_ALLOWED {
            None
        } else {
            Some(ctx.ledger.disk_files()?.len())
        };
        Ok(Limit {
            max_percent: self.max_percent,
            live,
        })
    }
}

impl Limit {
    /// True when a pass that would record `deletes` tombstones must hold
    /// them back.
    pub fn holds(&self, deletes: usize) -> bool {
        self.live
            .is_some_and(|live| !allows(deletes, live, self.max_percent))
    }
}

/// The guard rule: ten or fewer, or at most `max_percent` of `live`.
pub(crate) fn allows(deletes: usize, live: usize, max_percent: u8) -> bool {
    deletes <= ALWAYS_ALLOWED || (deletes as u128) * 100 <= (live as u128) * u128::from(max_percent)
}

/// True while the guard holds deletions back. Until a full pass records
/// them or a step confirms them, every local absence capture has not
/// recorded is held with them: a hinted pass does not tombstone it, and a
/// newer winner is installed over it.
pub(crate) fn holding(ledger: &Ledger) -> anyhow::Result<bool> {
    Ok(ledger
        .pending_at(WHOLE)?
        .contains(&PendingKind::DeleteGuard))
}

/// Why the root cannot be listed, or `None` when it can.
pub(crate) fn root_problem(root: &Path) -> Option<String> {
    fs::read_dir(root)
        .err()
        .map(|error| format!("listing the workspace root: {error}"))
}

/// True when the file at `path` was last known larger than `max_size`: its
/// absence is not a deletion.
pub(crate) fn exempt(ctx: &Ctx<'_>, path: &RelPath) -> anyhow::Result<bool> {
    Ok(matches!(
        ctx.ledger.disk(&Target::File(path.clone()))?,
        Some(Value::Blob { len, .. }) if ctx.policy.too_large(len)
    ))
}

/// Records the workspace-wide outcome of a pass that could list the root.
/// A full pass that holds nothing back clears the guard row; a hinted pass
/// does not see every deletion, so it only ever sets it.
pub(crate) fn report(
    ctx: &mut Ctx<'_>,
    full: bool,
    held: Option<usize>,
    now: i64,
) -> anyhow::Result<()> {
    ctx.ledger
        .clear_pending(WHOLE, &[PendingKind::Unreadable])?;
    match held {
        Some(count) => {
            ctx.ledger
                .set_pending(WHOLE, PendingKind::DeleteGuard, &count.to_string(), now)
        }
        None if full => ctx.ledger.clear_pending(WHOLE, &[PendingKind::DeleteGuard]),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::allows;

    #[test]
    fn ten_or_fewer_deletes_always_pass() {
        assert!(allows(10, 0, 0));
        assert!(!allows(11, 0, 100));
    }

    #[test]
    fn more_than_ten_need_the_percentage() {
        assert!(allows(50, 100, 50));
        assert!(!allows(51, 100, 50));
        assert!(allows(100, 100, 100));
        assert!(!allows(11, 100, 10));
    }
}
