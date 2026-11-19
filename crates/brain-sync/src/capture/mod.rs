//! Capture (design 4.5, plan unit M1.6): find local changes by `lstat`
//! against the index, stage and hash only what changed, and record one
//! revision per pass (cut at 1,000 mutations, C18).
//!
//! This is M1's version: a full scan or the hinted paths, regular files only.
//! M2 adds excludes, `pending` rows, the stable-read check and the delete
//! guard.

mod scan;
mod stage;

use std::collections::{BTreeMap, BTreeSet};

use crate::engine::Ctx;
use crate::ledger::{Blob, Entry};
use crate::model::{Mutation, RelPath, Target, Value, seal};
use crate::register::{clamp_at, winner};

pub(crate) use stage::{Stat, hash_file, lstat, place, stage};

/// A revision holds at most this many mutations (C18).
const MAX_MUTATIONS: usize = 1_000;

/// Which paths one capture pass looks at.
pub(crate) enum Scope<'a> {
    /// Every file under the root, every file the ledger thinks is on disk,
    /// and these hints.
    All(&'a BTreeSet<RelPath>),
    /// These hints only.
    Paths(&'a BTreeSet<RelPath>),
}

/// A local change capture found, with the index entry to store once its
/// revision is recorded (`None` removes the entry).
struct Found {
    mutation: Mutation,
    path: RelPath,
    entry: Option<Entry>,
}

/// Runs one capture pass. Returns how many revisions it recorded.
pub(crate) fn run(ctx: &mut Ctx<'_>, actor: &str, scope: &Scope<'_>) -> anyhow::Result<usize> {
    let (root, staging) = (&ctx.paths.root, &ctx.paths.staging);
    let mut paths: BTreeSet<RelPath> = match scope {
        Scope::All(hints) => {
            let mut all = scan::scan(root, staging)?;
            all.extend(ctx.ledger.disk_files()?);
            all.extend(hints.iter().cloned());
            all
        }
        Scope::Paths(hints) => (*hints).clone(),
    };
    paths.retain(|path| !scan::ignored(path, root, staging));

    let now = ctx.clock.now_ms();
    let mut found = Vec::new();
    for path in paths {
        if let Some(change) = examine(ctx, &path, now)? {
            found.push(change);
        }
    }
    let mut recorded = 0;
    for chunk in found.chunks(MAX_MUTATIONS) {
        let mutations = chunk.iter().map(|change| change.mutation.clone()).collect();
        let revision = seal(ctx.ledger.replica(), actor, now, mutations)?;
        if ctx.ledger.record_local(&revision)? {
            recorded += 1;
        }
        for change in chunk {
            set_entry(ctx, &change.path, change.entry.as_ref())?;
        }
    }
    Ok(recorded)
}

/// Compares one path with the index and the registers (contract 5.3): no
/// change, an adoption, or a new mutation observing the shown set.
fn examine(ctx: &mut Ctx<'_>, path: &RelPath, now: i64) -> anyhow::Result<Option<Found>> {
    let full = path.under(&ctx.paths.root);
    let known = ctx.ledger.entry(path)?;
    let (value, entry, mtime_ms) = match lstat(&full)? {
        Some(meta) if meta.is_file() => {
            let stat = Stat::of(&meta);
            if known.is_some_and(|entry| stat.matches(&entry)) {
                return Ok(None);
            }
            let Some((sha256, len)) = stage(ctx.paths, &full)? else {
                return Ok(None);
            };
            let remote = ctx.ledger.blob(sha256)?.is_some_and(|blob| blob.remote);
            ctx.ledger.put_blob(
                sha256,
                &Blob {
                    len,
                    staged: true,
                    remote,
                },
            )?;
            let entry = stat.entry(sha256);
            if known.is_some_and(|known| known.sha256 == sha256) {
                ctx.ledger.put_entry(path, &entry)?;
                return Ok(None);
            }
            (
                Value::Blob { sha256, len },
                Some(entry),
                Some(stat.mtime_ms()),
            )
        }
        // Not a regular file: M2 records it as pending.
        Some(_) => return Ok(None),
        None => (Value::Deleted, None, None),
    };

    let target = Target::File(path.clone());
    if ctx.ledger.disk(&target)?.unwrap_or(Value::Deleted) == value {
        set_entry(ctx, path, entry.as_ref())?;
        return Ok(None);
    }
    let candidates = ctx.ledger.candidates(&target)?;
    if winner(&candidates).is_some_and(|winner| winner.value == value) {
        ctx.ledger.adopt_file(path, &value, entry.as_ref())?;
        return Ok(None);
    }
    let at = clamp_at(
        mtime_ms.unwrap_or(now),
        ctx.ledger.newest_shown_at(&target)?,
        now,
    );
    Ok(Some(Found {
        mutation: Mutation {
            observed: ctx.ledger.shown(&target)?,
            target,
            value,
            at,
            mtime_ms,
            ext: BTreeMap::new(),
        },
        path: path.clone(),
        entry,
    }))
}

fn set_entry(ctx: &mut Ctx<'_>, path: &RelPath, entry: Option<&Entry>) -> anyhow::Result<()> {
    match entry {
        Some(entry) => ctx.ledger.put_entry(path, entry),
        None => ctx.ledger.remove_entry(path),
    }
}
