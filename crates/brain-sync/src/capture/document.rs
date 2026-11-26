//! Capture of a document (plan unit M3.2, contracts 5.3 and 5.9): a path a
//! table adapter claims. The stat gate decides whether to look; the
//! adapter reads the cells; the cells are diffed against the document's
//! cells in `disk`. The same rule records what a guarded write finds in the
//! file before it writes (see `materialize::document`).

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

use super::first_sight::{self, Sight};
use super::path::Observed;
use super::stage::{Fingerprint, Stat, hash_file, lstat, stable};
use super::{Examined, set_entry};
use crate::engine::Ctx;
use crate::ledger::PendingKind;
use crate::model::{Mutation, RelPath, Target, Value};
use crate::register::{clamp_at, winner};
use crate::table::{self, Cells, TableAdapter, TableError};

/// Compares one document with the index and its cells in `disk`.
pub(super) fn examine(
    ctx: &mut Ctx<'_>,
    adapter: &dyn TableAdapter,
    path: &RelPath,
    seen: Observed,
    now: i64,
    hashed: &mut usize,
) -> anyhow::Result<Examined> {
    let root = ctx.paths.root.clone();
    let (cells, entry, edit_ms) = match seen {
        Observed::File(meta) => {
            let stat = Stat::of(&meta);
            let known = ctx.ledger.entry(path)?;
            if known.is_some_and(|entry| stat.matches(&entry)) {
                return Ok(Examined::Clean);
            }
            *hashed += 1;
            let full = path.under(&root);
            let (sha256, len) = match hash_file(&full) {
                Ok(hashed) => hashed,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(changing(path)),
                Err(error) => {
                    return Ok(problem(
                        path,
                        PendingKind::Unreadable,
                        format!("reading: {error}"),
                    ));
                }
            };
            // The same digest as the entry is not enough to call the
            // document clean: a crash after a local revision leaves the
            // entry behind `disk`, so the cells are diffed with `disk`.
            let entry = stat.entry(sha256);
            let cells = match read(adapter, &root, path) {
                Ok(cells) => cells,
                Err(examined) => return Ok(examined),
            };
            let unchanged = lstat(&full)?.is_some_and(|after| {
                stable(&Fingerprint::of(&meta), &Fingerprint::of(&after), len)
            });
            if !unchanged {
                return Ok(changing(path));
            }
            (cells.unwrap_or_default(), Some(entry), stat.mtime_ms())
        }
        Observed::Absent | Observed::Dir | Observed::Blocked { .. } => {
            match read(adapter, &root, path) {
                Ok(cells) => (cells.unwrap_or_default(), None, now),
                Err(examined) => return Ok(examined),
            }
        }
        Observed::Unsupported { at, detail } => {
            return Ok(problem(&at, PendingKind::Unsupported, detail));
        }
        Observed::Unreadable(detail) => {
            return Ok(problem(path, PendingKind::Unreadable, detail));
        }
    };
    let mutations = changes(ctx, path, &cells, edit_ms, now)?;
    if mutations.is_empty() {
        set_entry(ctx, path, entry.as_ref())?;
        return Ok(Examined::Clean);
    }
    Ok(Examined::Document { mutations, entry })
}

/// The local mutations that take the document at `doc` from its cells in
/// `disk` to `cells`, edited at `edit_ms` (contract 5.3). A changed cell
/// that the document's candidates already want is adopted instead. Each mutation
/// observes its target's shown set; a row's tombstone also observes the
/// shown sets of the row's fields on disk, so it is later than every field
/// value it saw, and a field edit it never saw can be told apart.
pub(crate) fn changes(
    ctx: &mut Ctx<'_>,
    doc: &RelPath,
    cells: &Cells,
    edit_ms: i64,
    now: i64,
) -> anyhow::Result<Vec<Mutation>> {
    let disk = ctx.ledger.doc_disk(doc)?;
    let changed = table::diff(&disk, cells);
    if changed.is_empty() {
        return Ok(Vec::new());
    }
    let candidates = ctx.ledger.doc_candidates(doc)?;
    let visible = table::visible_rows(&candidates);
    if disk.is_empty() && ctx.join.active() {
        let sight = Sight {
            doc,
            candidates: &candidates,
            visible: &visible,
            edit_ms,
            now,
        };
        if let Some(base) = first_sight::base(ctx, &sight) {
            return first_sight::merge(ctx, &sight, cells, &base);
        }
        first_sight::note(ctx, &sight, &changed)?;
    }
    let mut out = Vec::new();
    for (target, value) in changed {
        if adopts(ctx, &target, &value, &visible)? {
            ctx.ledger.adopt(&target, &value)?;
            continue;
        }
        let mut observed = ctx.ledger.shown(&target)?;
        let mut newest = ctx.ledger.newest_shown_at(&target)?;
        if value == Value::Deleted && matches!(target, Target::Row { .. }) {
            for field in disk.keys().filter(|field| table::in_row(field, &target)) {
                observed.extend(ctx.ledger.shown(field)?);
                newest = newest.max(ctx.ledger.newest_shown_at(field)?);
            }
        }
        out.push(Mutation {
            at: clamp_at(edit_ms, newest, now),
            target,
            value,
            observed,
            mtime_ms: None,
            ext: BTreeMap::new(),
        });
    }
    Ok(out)
}

/// True when the captured `value` of `target` is what the document's
/// candidates already want there, so it is adopted. A row's wanted value
/// follows the row rule: a row a newer field edit keeps visible is wanted
/// `Present` although its `Row` winner is `Deleted`, so deleting it again
/// is a new tombstone. Any other cell is wanted at its winner's value.
pub(super) fn adopts(
    ctx: &Ctx<'_>,
    target: &Target,
    value: &Value,
    visible: &BTreeSet<Target>,
) -> anyhow::Result<bool> {
    if matches!(target, Target::Row { .. }) {
        let wanted = if visible.contains(target) {
            Value::Present
        } else {
            Value::Deleted
        };
        return Ok(*value == wanted);
    }
    Ok(winner(&ctx.ledger.candidates(target)?).is_some_and(|best| best.value == *value))
}

/// The adapter's cells, or what capture reports instead.
fn read(
    adapter: &dyn TableAdapter,
    root: &Path,
    path: &RelPath,
) -> Result<Option<Cells>, Examined> {
    adapter.read(root, path).map_err(|error| match error {
        TableError::Invalid(why) => problem(path, PendingKind::InvalidTable, why),
        TableError::Busy => Examined::Retry,
        TableError::Io(error) => {
            problem(path, PendingKind::Unreadable, format!("reading: {error}"))
        }
    })
}

fn problem(path: &RelPath, kind: PendingKind, detail: String) -> Examined {
    Examined::Problem {
        path: path.to_string(),
        kind,
        detail,
    }
}

fn changing(path: &RelPath) -> Examined {
    problem(
        path,
        PendingKind::Changing,
        "the file changed while it was read".to_owned(),
    )
}
