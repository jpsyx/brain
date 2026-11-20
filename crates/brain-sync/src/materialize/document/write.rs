//! The guarded write of one document (steps 1 to 3 of `document`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::anyhow;

use super::safety;
use crate::capture::{Stat, document::changes, entity, hash_file, holding, lstat, seal_all};
use crate::engine::Ctx;
use crate::ledger::{DocumentWrite, Entry, Prior};
use crate::model::{Mutation, RelPath, Revision, Target, Value};
use crate::register::clamp_at;
use crate::table::{self, Cells, TableAdapter, TableError, TableHistory, on_disk};
use crate::testing::{CrashPoint, Crashed};

/// What one guarded write came to.
pub(super) enum Written {
    /// On disk and in the ledger. `recheck`: the file changed again right
    /// after the write, so capture should look at it.
    Applied {
        recheck: bool,
    },
    Guard,
    /// The path changed under the adapter's lock so that it is no longer
    /// safe to write (see `safety`).
    Moved,
    Invalid(String),
    Busy,
}

/// Why `decide` stopped the write. Nothing was recorded.
enum Stop {
    Guard,
    Moved,
    Invalid(String),
    Failed(anyhow::Error),
}

impl Stop {
    /// What `decide` returns to the adapter, which returns it unwritten.
    fn table_error(&self) -> TableError {
        match self {
            Self::Invalid(why) => TableError::Invalid(why.clone()),
            Self::Guard | Self::Moved | Self::Failed(_) => TableError::Busy,
        }
    }
}

/// The guarded write of one document.
pub(super) fn write(
    ctx: &mut Ctx<'_>,
    adapter: &dyn TableAdapter,
    doc: &RelPath,
) -> anyhow::Result<Written> {
    let root = ctx.paths.root.clone();
    let history = History(RefCell::new(ctx.ledger.doc_texts(doc)?));
    let mut stop = None;
    let mut asked = None;
    let result = {
        let mut decide = |current: &Cells| match decide(ctx, adapter, doc, current, &history) {
            Ok(desired) => {
                asked = Some(desired.clone());
                Ok(desired)
            }
            Err(why) => {
                let error = why.table_error();
                stop = Some(why);
                Err(error)
            }
        };
        adapter.write(&root, doc, &history, &mut decide)
    };
    match stop {
        Some(Stop::Guard) => return Ok(Written::Guard),
        Some(Stop::Moved) => return Ok(Written::Moved),
        Some(Stop::Invalid(why)) => return Ok(Written::Invalid(why)),
        Some(Stop::Failed(error)) => {
            if !error.is::<Crashed>() {
                ctx.ledger.drop_document_write(doc)?;
            }
            return Err(error);
        }
        None => {}
    }
    let written = match result {
        Ok(written) => written,
        Err(error) => {
            ctx.ledger.drop_document_write(doc)?;
            return match error {
                TableError::Invalid(why) => Ok(Written::Invalid(why)),
                TableError::Busy => Ok(Written::Busy),
                TableError::Io(error) => Err(anyhow!(error)),
            };
        }
    };
    let after = fingerprint(&doc.under(&root))?;
    ctx.ledger.wrote_document(doc, &written, after)?;
    ctx.hooks.crash(CrashPoint::AfterTableWrite)?;
    let asked =
        asked.ok_or_else(|| anyhow!("the adapter wrote {doc} without asking what to write"))?;
    let recheck = finish(ctx, adapter, doc, &asked, &written)?;
    Ok(Written::Applied { recheck })
}

/// The fingerprint of the file at `full`, `None` when it is absent.
pub(super) fn fingerprint(full: &Path) -> anyhow::Result<Option<Prior>> {
    Ok(lstat(full)?.map(|meta| {
        let stat = Stat::of(&meta);
        Prior {
            size: stat.size,
            mtime_ns: stat.mtime_ns,
            inode: stat.inode,
        }
    }))
}

/// Step 1, inside the adapter's lock: records what `current` changed since
/// capture last looked, journals the write and returns the desired cells.
/// Stops, recording nothing, when the path is no longer safe to write, when
/// a table that must exist is missing (an absent file is an empty table
/// only while the ledger knows none of its cells, as on a joining Mac), and
/// when the changes hold tombstones the delete guard holds back.
fn decide(
    ctx: &mut Ctx<'_>,
    adapter: &dyn TableAdapter,
    doc: &RelPath,
    current: &Cells,
    history: &History,
) -> Result<Cells, Stop> {
    if safety::observed(ctx, doc).is_some() {
        return Err(Stop::Moved);
    }
    let full = doc.under(&ctx.paths.root);
    let prior = fingerprint(&full).map_err(Stop::Failed)?;
    if prior.is_none() {
        let known = !on_disk(&ctx.ledger.doc_disk(doc).map_err(Stop::Failed)?).is_empty();
        if let (true, Err(TableError::Invalid(why))) = (known, adapter.read(&ctx.paths.root, doc)) {
            return Err(Stop::Invalid(why));
        }
    }
    record(ctx, doc, current, history, prior).map_err(Stop::Failed)?
}

/// The recording half of `decide`.
fn record(
    ctx: &mut Ctx<'_>,
    doc: &RelPath,
    current: &Cells,
    history: &History,
    prior: Option<Prior>,
) -> anyhow::Result<Result<Cells, Stop>> {
    let now = ctx.clock.now_ms();
    let edit_ms = prior.map_or(now, |prior| prior.mtime_ns.div_euclid(1_000_000));
    let mutations = changes(ctx, doc, current, edit_ms, now)?;
    let deletes = mutations.iter().filter(|mutation| entity(mutation)).count();
    if deletes > 0
        && !ctx.guard.confirmed
        && (holding(ctx.ledger)? || ctx.guard.holds(deletes, ctx.ledger)?)
    {
        return Ok(Err(Stop::Guard));
    }
    for revision in seal_all(ctx.ledger.replica(), ctx.actor, now, mutations)? {
        ctx.ledger.record_local(&revision)?;
        ctx.hooks.crash(CrashPoint::AfterLocalRevision)?;
        history.learn(&revision);
    }
    let desired = table::desired(&ctx.ledger.doc_candidates(doc)?);
    ctx.ledger.begin_document(&DocumentWrite {
        path: doc.clone(),
        desired: desired.clone(),
        prior,
        written: None,
        after: None,
        started: now,
    })?;
    Ok(Ok(desired))
}

/// Step 3: records the domain rules' edits and commits the write. True when
/// the file no longer holds what was written, so capture must look again.
pub(super) fn finish(
    ctx: &mut Ctx<'_>,
    adapter: &dyn TableAdapter,
    doc: &RelPath,
    asked: &Cells,
    written: &Cells,
) -> anyhow::Result<bool> {
    let now = ctx.clock.now_ms();
    let edits = domain_edits(ctx, asked, written, now)?;
    let revisions: Vec<Revision> = seal_all(ctx.ledger.replica(), ctx.actor, now, edits)?;
    let (entry, recheck) = refreshed(ctx, adapter, doc, written)?;
    ctx.ledger
        .finish_document(doc, written, &revisions, entry.as_ref())?;
    Ok(recheck)
}

/// The cells the adapter wrote differently from `asked`, as local mutations
/// that observe every candidate of their target. A row's tombstone also
/// observes its fields' candidates, as a captured one does.
fn domain_edits(
    ctx: &Ctx<'_>,
    asked: &Cells,
    written: &Cells,
    now: i64,
) -> anyhow::Result<Vec<Mutation>> {
    let targets: BTreeSet<&Target> = asked.keys().chain(written.keys()).collect();
    let mut out = Vec::new();
    for target in targets {
        if asked.get(target) == written.get(target) || filled(target, asked, written) {
            continue;
        }
        let value = written.get(target).cloned().unwrap_or(Value::Deleted);
        let row_gone = table::row_of(target).is_some_and(|row| !written.contains_key(&row));
        if value == Value::Deleted && row_gone {
            continue;
        }
        let mut candidates = ctx.ledger.candidates(target)?;
        if value == Value::Deleted && matches!(target, Target::Row { .. }) {
            for field in asked.keys().filter(|field| table::in_row(field, target)) {
                candidates.extend(ctx.ledger.candidates(field)?);
            }
        }
        let newest = candidates.iter().map(|candidate| candidate.at).max();
        out.push(Mutation {
            target: target.clone(),
            value,
            observed: candidates.iter().map(|candidate| candidate.rev).collect(),
            at: clamp_at(now, newest, now),
            mtime_ms: None,
            ext: BTreeMap::new(),
        });
    }
    Ok(out)
}

/// True when `target` is a field `asked` left out and the adapter wrote as
/// empty text, as one whose rows all carry the same columns does. That is
/// no edit: published, it would override a value this replica has not seen.
fn filled(target: &Target, asked: &Cells, written: &Cells) -> bool {
    matches!(target, Target::Field { .. })
        && !asked.contains_key(target)
        && written.get(target) == Some(&Value::Text(String::new()))
}

/// The entry of the file as written: its stat and digest, when a stable
/// read finds exactly the written cells. Otherwise no entry, and true when
/// a file is there, so capture reads it again.
fn refreshed(
    ctx: &Ctx<'_>,
    adapter: &dyn TableAdapter,
    doc: &RelPath,
    written: &Cells,
) -> anyhow::Result<(Option<Entry>, bool)> {
    let full = doc.under(&ctx.paths.root);
    let Some(before) = lstat(&full)? else {
        return Ok((None, !written.is_empty()));
    };
    let Ok((sha256, len)) = hash_file(&full) else {
        return Ok((None, true));
    };
    let read = adapter.read(&ctx.paths.root, doc);
    let after = lstat(&full)?;
    let stat = Stat::of(&before);
    let same = matches!(read, Ok(Some(ref cells)) if cells == written)
        && after.is_some_and(|after| Stat::of(&after) == stat && stat.size == len);
    Ok(if same {
        (Some(stat.entry(sha256)), false)
    } else {
        (None, true)
    })
}

/// Every text value the document's history holds, by field name, plus the
/// values recorded while the adapter holds its lock.
struct History(RefCell<BTreeMap<String, BTreeSet<String>>>);

impl History {
    fn learn(&self, revision: &Revision) {
        let mut texts = self.0.borrow_mut();
        for mutation in &revision.mutations {
            if let (Target::Field { field, .. }, Value::Text(text)) =
                (&mutation.target, &mutation.value)
            {
                texts.entry(field.clone()).or_default().insert(text.clone());
            }
        }
    }
}

impl TableHistory for History {
    fn texts(&self, field: &str) -> Vec<String> {
        self.0
            .borrow()
            .get(field)
            .map(|texts| texts.iter().cloned().collect())
            .unwrap_or_default()
    }
}
