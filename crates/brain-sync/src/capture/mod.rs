//! Capture (design 4.5, plan units M1.6 and M2.1): find local changes by
//! `lstat` against the index, stage and hash only what changed, and record
//! one revision per pass (cut at 1,000 mutations, C18), plus one per changed
//! file over the large threshold (M2.5).
//!
//! Paths the policy skips are never looked at. A path capture cannot read
//! becomes a `pending` row and the pass goes on. A root it cannot list, or a
//! pass that would tombstone too much, records no tombstones (M2.2).

mod displaced;
mod glob;
mod path;
mod policy;
mod scan;
mod stage;
mod tombstone;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::Metadata;

use crate::engine::Ctx;
use crate::ledger::{Blob, Entry, PendingKind, Problems};
use crate::model::{Digest, Mutation, RelPath, RevisionId, Target, Value, seal};
use crate::register::{clamp_at, winner};
use crate::staging;
use crate::testing::CrashPoint;

pub(crate) use displaced::displaced;
pub(crate) use path::{Observed, observe};
pub(crate) use policy::Policy;
pub(crate) use stage::{Staged, Stat, hash_file, lstat, place, stage};
pub(crate) use tombstone::{DeleteGuard, holding};

/// A revision holds at most this many mutations (C18).
const MAX_MUTATIONS: usize = 1_000;

/// The kinds of `pending` row capture owns.
pub(crate) const CAPTURE_KINDS: [PendingKind; 3] = [
    PendingKind::Unreadable,
    PendingKind::Changing,
    PendingKind::Unsupported,
];

/// Which paths one capture pass looks at.
pub(crate) enum Scope<'a> {
    /// Every file under the root, every file the ledger thinks is on disk,
    /// and these hints.
    All(&'a BTreeSet<RelPath>),
    /// These hints only.
    Paths(&'a BTreeSet<RelPath>),
}

/// What one capture pass did.
#[derive(Debug, Default)]
pub(crate) struct Pass {
    /// Revisions recorded.
    pub recorded: usize,
    /// Files whose content was read.
    pub hashed: usize,
    /// Paths that changed while they were read, to capture again.
    pub retry: Vec<RelPath>,
}

/// A local change capture found, with the index entry to store once its
/// revision is recorded (`None` removes the entry).
struct Found {
    mutation: Mutation,
    path: RelPath,
    entry: Option<Entry>,
}

/// What looking at one path came to.
enum Examined {
    /// Nothing to record. The path has no problem.
    Clean,
    Change(Box<Found>),
    /// A problem, reported at `path` (the path or the ancestor at fault).
    Problem {
        path: String,
        kind: PendingKind,
        detail: String,
    },
    /// Over `max_size`: left alone.
    Skipped,
}

/// Runs one capture pass.
pub(crate) fn run(
    ctx: &mut Ctx<'_>,
    actor: &str,
    scope: &Scope<'_>,
    guard: DeleteGuard,
) -> anyhow::Result<Pass> {
    let root = ctx.paths.root.clone();
    let now = ctx.clock.now_ms();
    let mut problems = Problems::new();
    let unlisted = match scope {
        Scope::All(_) => None,
        Scope::Paths(_) => tombstone::root_problem(&root),
    };
    if let Some(detail) = unlisted {
        return unknown_root(ctx, &detail, now);
    }
    let observed: BTreeMap<RelPath, Observed> = match scope {
        Scope::All(hints) => {
            let walk = match scan::walk(&root, ctx.policy) {
                Ok(walk) => walk,
                Err(detail) => return unknown_root(ctx, &detail, now),
            };
            let mut observed: BTreeMap<RelPath, Observed> = walk
                .files
                .iter()
                .map(|(path, meta)| (path.clone(), Observed::File(meta.clone())))
                .collect();
            for path in ctx
                .ledger
                .disk_files()?
                .into_iter()
                .chain(hints.iter().cloned())
            {
                if !observed.contains_key(&path) && !walk.blocks(&path) {
                    let seen = observe(&root, &path);
                    observed.insert(path, seen);
                }
            }
            problems.extend(walk.problems);
            observed
        }
        Scope::Paths(hints) => hints
            .iter()
            .map(|path| (path.clone(), observe(&root, path)))
            .collect(),
    };

    let limit = guard.limit(ctx, &observed)?;
    // A hinted pass sees too little to judge a mass deletion: while the
    // guard holds, the absences it finds stay held for the full pass.
    let hold_absent =
        matches!(scope, Scope::Paths(_)) && !guard.confirmed && tombstone::holding(ctx.ledger)?;
    let mut pass = Pass::default();
    let mut found = Vec::new();
    let mut clean = Vec::new();
    for (path, seen) in observed {
        if ctx.policy.skips(&path, false) || (hold_absent && seen.is_gone()) {
            continue;
        }
        match examine(ctx, &path, seen, now, &mut pass.hashed)? {
            Examined::Clean => clean.push(path),
            Examined::Change(change) => {
                clean.push(path);
                found.push(*change);
            }
            Examined::Problem {
                path: at,
                kind,
                detail,
            } => {
                if kind == PendingKind::Changing {
                    pass.retry.push(path);
                }
                problems.insert((at, kind), detail);
            }
            Examined::Skipped => {}
        }
    }
    let deletes = found
        .iter()
        .filter(|change| change.mutation.value == Value::Deleted)
        .count();
    let held = limit.holds(deletes).then_some(deletes);
    if held.is_some() {
        found.retain(|change| change.mutation.value != Value::Deleted);
    }
    for chunk in &revisions(ctx, found)? {
        let mutations = chunk.iter().map(|change| change.mutation.clone()).collect();
        let revision = seal(ctx.ledger.replica(), actor, now, mutations)?;
        if ctx.ledger.record_local(&revision)? {
            pass.recorded += 1;
        }
        ctx.hooks.crash(CrashPoint::AfterLocalRevision)?;
        for change in chunk {
            set_entry(ctx, &change.path, change.entry.as_ref())?;
        }
    }
    tombstone::report(ctx, matches!(scope, Scope::All(_)), held, now)?;
    report(ctx, scope, &clean, &problems, now)?;
    Ok(pass)
}

/// Splits a pass's changes into revisions, so that a revision waiting to be
/// placed holds back only what it must. A large file is its own revision,
/// so a long upload holds back only later revisions of that file. A change
/// to a target an unplaced outbox revision changes waits for that revision
/// anyway (the placement rule of M2.5), so it shares a revision only with
/// changes that wait for exactly the same ones: an unrelated edit is never
/// held back by it (M2 review). Each group is cut at [`MAX_MUTATIONS`].
fn revisions(ctx: &Ctx<'_>, found: Vec<Found>) -> anyhow::Result<Vec<Vec<Found>>> {
    let mut groups: BTreeMap<BTreeSet<RevisionId>, Vec<Found>> = BTreeMap::new();
    let mut large = Vec::new();
    for change in found {
        if matches!(change.mutation.value, Value::Blob { len, .. } if ctx.transfers.is_large(len)) {
            large.push(vec![change]);
        } else {
            let waits_for = ctx.ledger.unplaced_on(&change.mutation.target)?;
            groups.entry(waits_for).or_default().push(change);
        }
    }
    let mut out = Vec::new();
    for group in groups.into_values() {
        let mut group = group.into_iter().peekable();
        while group.peek().is_some() {
            out.push(group.by_ref().take(MAX_MUTATIONS).collect());
        }
    }
    out.extend(large);
    Ok(out)
}

/// The root could not be listed: nothing is known, so nothing is recorded.
fn unknown_root(ctx: &mut Ctx<'_>, detail: &str, now: i64) -> anyhow::Result<Pass> {
    ctx.ledger
        .set_pending(tombstone::WHOLE, PendingKind::Unreadable, detail, now)?;
    Ok(Pass::default())
}

/// Writes the pass's problems. A full pass replaces every capture row; a
/// hinted pass clears the rows of the paths it found clean.
fn report(
    ctx: &mut Ctx<'_>,
    scope: &Scope<'_>,
    clean: &[RelPath],
    problems: &Problems,
    now: i64,
) -> anyhow::Result<()> {
    if matches!(scope, Scope::All(_)) {
        return ctx.ledger.replace_pending(&CAPTURE_KINDS, problems, now);
    }
    for path in clean {
        ctx.ledger.clear_pending(path.as_str(), &CAPTURE_KINDS)?;
    }
    for ((path, kind), detail) in problems {
        let others: Vec<PendingKind> = CAPTURE_KINDS
            .into_iter()
            .filter(|other| other != kind)
            .collect();
        ctx.ledger.clear_pending(path, &others)?;
        ctx.ledger.set_pending(path, *kind, detail, now)?;
    }
    Ok(())
}

/// Compares one path with the index and the registers (contract 5.3): no
/// change, an adoption, a new mutation observing the shown set, or a
/// problem.
fn examine(
    ctx: &mut Ctx<'_>,
    path: &RelPath,
    seen: Observed,
    now: i64,
    hashed: &mut usize,
) -> anyhow::Result<Examined> {
    let known = ctx.ledger.entry(path)?;
    let mut fresh_copy = None;
    let (value, entry, mtime_ms) = match seen {
        Observed::File(meta) => {
            if ctx.policy.too_large(meta.len()) {
                return Ok(Examined::Skipped);
            }
            let stat = Stat::of(&meta);
            if known.is_some_and(|entry| stat.matches(&entry)) {
                return Ok(Examined::Clean);
            }
            *hashed += 1;
            let (sha256, len, fresh) = match read(ctx, path, &meta)? {
                Ok(staged) => staged,
                Err((kind, detail)) => {
                    return Ok(Examined::Problem {
                        path: path.to_string(),
                        kind,
                        detail,
                    });
                }
            };
            let entry = stat.entry(sha256);
            // A copy this read staged is dropped unless it is recorded.
            fresh_copy = fresh.then_some(sha256);
            if known.is_some_and(|known| known.sha256 == sha256) {
                ctx.ledger.put_entry(path, &entry)?;
                return discard(ctx, fresh_copy);
            }
            (
                Value::Blob { sha256, len },
                Some(entry),
                Some(stat.mtime_ms()),
            )
        }
        // A directory, or a file where a parent directory should be, means
        // the file is gone.
        Observed::Absent | Observed::Dir | Observed::Blocked { .. } => {
            if tombstone::exempt(ctx, path)? {
                return Ok(Examined::Skipped);
            }
            (Value::Deleted, None, None)
        }
        Observed::Unsupported { at, detail } => {
            return Ok(Examined::Problem {
                path: at.to_string(),
                kind: PendingKind::Unsupported,
                detail,
            });
        }
        Observed::Unreadable(detail) => {
            return Ok(Examined::Problem {
                path: path.to_string(),
                kind: PendingKind::Unreadable,
                detail,
            });
        }
    };

    let target = Target::File(path.clone());
    if ctx.ledger.disk(&target)?.unwrap_or(Value::Deleted) == value {
        set_entry(ctx, path, entry.as_ref())?;
        return discard(ctx, fresh_copy);
    }
    let candidates = ctx.ledger.candidates(&target)?;
    if winner(&candidates).is_some_and(|winner| winner.value == value) {
        ctx.ledger.adopt_file(path, &value, entry.as_ref())?;
        return discard(ctx, fresh_copy);
    }
    let at = clamp_at(
        mtime_ms.unwrap_or(now),
        ctx.ledger.newest_shown_at(&target)?,
        now,
    );
    Ok(Examined::Change(Box::new(Found {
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
    })))
}

/// A staged file's digest and length, and whether the copy is fresh.
type Read = (Digest, u64, bool);

/// A path found clean: the copy its read staged, if it was the first, is
/// not kept, since no revision refers to it.
fn discard(ctx: &mut Ctx<'_>, fresh_copy: Option<Digest>) -> anyhow::Result<Examined> {
    if let Some(digest) = fresh_copy {
        staging::unstage(ctx.ledger, ctx.paths, digest)?;
    }
    Ok(Examined::Clean)
}

/// Stages the file at `path` and records its blob, or says what stopped it.
/// Also says whether the copy is fresh: no staged copy was recorded before.
fn read(
    ctx: &mut Ctx<'_>,
    path: &RelPath,
    meta: &Metadata,
) -> anyhow::Result<Result<Read, (PendingKind, String)>> {
    let full = path.under(&ctx.paths.root);
    let after_clone = ctx.hooks.after_clone.as_deref_mut();
    let (sha256, len) = match stage(ctx.paths, &full, meta, after_clone)? {
        Staged::Done(sha256, len) => (sha256, len),
        Staged::Vanished | Staged::Changing => {
            return Ok(Err((
                PendingKind::Changing,
                "the file changed while it was read".to_owned(),
            )));
        }
        Staged::Unreadable(detail) => return Ok(Err((PendingKind::Unreadable, detail))),
    };
    ctx.hooks.crash(CrashPoint::AfterStage)?;
    let before = ctx.ledger.blob(sha256)?;
    ctx.ledger.put_blob(
        sha256,
        &Blob {
            len,
            staged: true,
            remote: before.is_some_and(|blob| blob.remote),
        },
    )?;
    Ok(Ok((sha256, len, !before.is_some_and(|blob| blob.staged))))
}

fn set_entry(ctx: &mut Ctx<'_>, path: &RelPath, entry: Option<&Entry>) -> anyhow::Result<()> {
    match entry {
        Some(entry) => ctx.ledger.put_entry(path, entry),
        None => ctx.ledger.remove_entry(path),
    }
}
