//! A table a join sees for the first time (plan unit M6.3): what the join
//! notes of it, and, with a common base, which of its cells are edits.
//!
//! Without a base every cell that differs from the store's is a local edit
//! stamped with the file's modification time, so the table written last
//! wins each such cell and the other side's value is a restorable loser.
//!
//! With a base (`EngineConfig::join_base`, the version both sides last
//! agreed on; milestone review), only the cells that differ from it are
//! local edits, as the legacy engine's three-way merge had it:
//!
//! | Local cell | Store's winner | Outcome |
//! | --- | --- | --- |
//! | equals the base | any, or none | Not an edit: the store's value is written, and a row the store no longer has is removed |
//! | differs from the base | equals the base | An edit that saw the store's version: it supersedes it, whatever the times |
//! | differs from the base | differs from it too | A concurrent edit: both kept, the newer current |
//! | gone, its row in the base | any | A deletion that saw the store's base-equal row and fields |

use std::collections::{BTreeMap, BTreeSet};

use super::document::adopts;
use crate::engine::Ctx;
use crate::join::newer;
use crate::ledger::{JoinNote, Newer};
use crate::model::{Mutation, RelPath, Target, Value};
use crate::register::{Candidate, clamp_at, winner};
use crate::table::{self, Cells, adapter_for};

/// What a table seen for the first time is compared with.
pub(super) struct Sight<'a> {
    pub doc: &'a RelPath,
    pub candidates: &'a BTreeMap<Target, Vec<Candidate>>,
    pub visible: &'a BTreeSet<Target>,
    /// When the local file was last modified.
    pub edit_ms: i64,
    pub now: i64,
}

impl Sight<'_> {
    fn held(&self, target: &Target) -> &[Candidate] {
        self.candidates.get(target).map_or(&[][..], Vec::as_slice)
    }
}

/// The base of the table: its cells in the join base, read by its own
/// adapter, when the store knows cells of it. A base the adapter cannot
/// read is none.
pub(super) fn base(ctx: &Ctx<'_>, sight: &Sight<'_>) -> Option<Cells> {
    if sight.candidates.is_empty() {
        return None;
    }
    let dir = ctx.paths.join_base.as_deref()?;
    let adapter = adapter_for(ctx.adapters, sight.doc)?;
    match adapter.read(dir, sight.doc) {
        Ok(cells) => cells,
        Err(error) => {
            ctx.log(&format!(
                "brain-sync capture: reading the join base of {} failed: {error:#}; treating it as no base",
                sight.doc.as_str()
            ));
            None
        }
    }
}

/// Notes what a join found in a table seen for the first time with no
/// base, before anything of it is recorded: published as new when the
/// store knew none of its cells; differing when a cell differs from what
/// the store wants there, newer locally only when every such local cell
/// wins; otherwise adopted. Its rows the store knew nothing of are noted
/// too.
pub(super) fn note(
    ctx: &mut Ctx<'_>,
    sight: &Sight<'_>,
    changed: &[(Target, Value)],
) -> anyhow::Result<()> {
    let at = clamp_at(sight.edit_ms, None, sight.now);
    let replica = ctx.ledger.replica();
    let mut sides = BTreeSet::new();
    let mut rows = Vec::new();
    for (target, value) in changed {
        if adopts(ctx, target, value, sight.visible)? {
            continue;
        }
        match winner(sight.held(target)) {
            Some(best) => {
                sides.insert(newer(at, replica, best));
            }
            None if matches!(target, Target::Row { .. }) && *value == Value::Present => {
                rows.push(target.clone());
            }
            None => {}
        }
    }
    let note = if sight.candidates.is_empty() {
        JoinNote::Published
    } else {
        differing(&sides)
    };
    ctx.join.note(ctx.ledger, sight.doc, note, &rows)
}

/// The local mutations of a table seen for the first time, merged against
/// `base` (see the module's table). Every cell that is not an edit is
/// adopted as what is on disk; the join's note is written before.
pub(super) fn merge(
    ctx: &mut Ctx<'_>,
    sight: &Sight<'_>,
    cells: &Cells,
    base: &Cells,
) -> anyhow::Result<Vec<Mutation>> {
    let edits: BTreeMap<Target, Value> = table::diff(base, cells).into_iter().collect();
    let mut adopt: Vec<(Target, Value)> = cells
        .iter()
        .filter(|(target, _)| !edits.contains_key(*target))
        .map(|(target, value)| (target.clone(), value.clone()))
        .collect();
    let at = clamp_at(sight.edit_ms, None, sight.now);
    let replica = ctx.ledger.replica();
    let mut sides = BTreeSet::new();
    let mut rows = Vec::new();
    let mut out = Vec::new();
    for (target, value) in edits {
        let held = sight.held(&target);
        if adopts(ctx, &target, &value, sight.visible)? {
            adopt.push((target, value));
            continue;
        }
        if value == Value::Deleted && held.is_empty() {
            continue;
        }
        let was = base.get(&target).unwrap_or(&Value::Deleted);
        match winner(held) {
            Some(best) if best.value != *was => {
                sides.insert(newer(at, replica, best));
            }
            None if matches!(target, Target::Row { .. }) && value == Value::Present => {
                rows.push(target.clone());
            }
            _ => {}
        }
        let mut seen: Vec<&Candidate> = held.iter().filter(|held| held.value == *was).collect();
        if value == Value::Deleted && matches!(target, Target::Row { .. }) {
            for (field, was) in base
                .iter()
                .filter(|(field, _)| table::in_row(field, &target))
            {
                seen.extend(sight.held(field).iter().filter(|held| held.value == *was));
            }
        }
        out.push(Mutation {
            at: clamp_at(
                sight.edit_ms,
                seen.iter().map(|seen| seen.at).max(),
                sight.now,
            ),
            observed: seen.iter().map(|seen| seen.rev).collect(),
            target,
            value,
            mtime_ms: None,
            ext: BTreeMap::new(),
        });
    }
    ctx.join
        .note(ctx.ledger, sight.doc, differing(&sides), &rows)?;
    for (target, value) in adopt {
        ctx.ledger.adopt(&target, &value)?;
    }
    Ok(out)
}

/// Differing with the newer side when any cell differed, newer locally only
/// when every local cell wins; otherwise adopted.
fn differing(sides: &BTreeSet<Newer>) -> JoinNote {
    if sides.contains(&Newer::Remote) {
        JoinNote::Differing(Newer::Remote)
    } else if sides.contains(&Newer::Local) {
        JoinNote::Differing(Newer::Local)
    } else {
        JoinNote::Adopted
    }
}
