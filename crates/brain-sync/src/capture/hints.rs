//! What a hinted pass looks at (plan unit M4.2): each hinted path, every
//! file below a hinted directory by a walk of it, and, for a hinted path
//! that is a directory or is gone, every path the ledger knows on disk below
//! it, so the files of a removed or renamed directory are found deleted.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::path::{Observed, observe};
use super::scan;
use crate::engine::Ctx;
use crate::ledger::{PendingKind, Problems};
use crate::model::RelPath;
use crate::table::adapter_for;

/// The paths a hinted pass examines, and the problems its walks found.
#[derive(Debug, Default)]
pub(super) struct Hinted {
    pub observed: BTreeMap<RelPath, Observed>,
    pub problems: Problems,
}

/// Expands `hints` as the module documentation says.
pub(super) fn expand(
    ctx: &Ctx<'_>,
    root: &Path,
    hints: &BTreeSet<RelPath>,
) -> anyhow::Result<Hinted> {
    let adapters = ctx.adapters;
    let claims = |path: &RelPath| adapter_for(adapters, path).is_some();
    let mut out = Hinted::default();
    for hint in hints {
        let seen = observe(root, hint);
        match seen {
            Observed::Dir if !ctx.policy.skips(hint, true) => {
                match scan::walk_under(root, Some(hint), ctx.policy, &claims) {
                    Ok(walk) => {
                        for known in ctx.ledger.disk_below(hint)? {
                            if !walk.files.contains_key(&known) && !walk.blocks(&known) {
                                let seen = observe(root, &known);
                                out.observed.insert(known, seen);
                            }
                        }
                        out.observed.extend(
                            walk.files
                                .into_iter()
                                .map(|(path, meta)| (path, Observed::File(meta))),
                        );
                        out.problems.extend(walk.problems);
                    }
                    Err(detail) => {
                        out.problems
                            .insert((hint.to_string(), PendingKind::Unreadable), detail);
                        continue;
                    }
                }
            }
            Observed::Absent | Observed::Blocked { .. } => {
                for known in ctx.ledger.disk_below(hint)? {
                    let seen = observe(root, &known);
                    out.observed.insert(known, seen);
                }
            }
            _ => {}
        }
        out.observed.insert(hint.clone(), seen);
    }
    Ok(out)
}
