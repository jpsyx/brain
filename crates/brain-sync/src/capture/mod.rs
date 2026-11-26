//! Capture (design 4.5, plan units M1.6, M2.1 and M3.2): find local changes
//! by `lstat` against the index, stage and hash only what changed, and record
//! one revision per pass (cut at 1,000 mutations, C18), plus one per changed
//! file over the large threshold (M2.5).
//!
//! A path a table adapter claims is a document, captured as cells (see
//! `document`); claims are tested before excludes and size limits. Other
//! paths the policy skips are never looked at. A path capture cannot read
//! becomes a `pending` row and the pass goes on. A root it cannot list, or a
//! pass that would tombstone too many files and rows, records no tombstones
//! (M2.2).

mod displaced;
pub(crate) mod document;
mod file;
mod first_sight;
mod glob;
mod hints;
mod path;
mod policy;
pub(crate) mod scan;
mod stage;
mod tombstone;

use std::collections::{BTreeMap, BTreeSet};

use crate::engine::Ctx;
use crate::ledger::{Entry, PendingKind, Problems};
use crate::model::{Mutation, RelPath, ReplicaId, Revision, RevisionId, Value, seal};
use crate::table::adapter_for;
use crate::testing::CrashPoint;

pub(crate) use displaced::displaced;
pub(crate) use path::{Observed, observe};
pub(crate) use policy::Policy;
pub use policy::SkipRules;
pub(crate) use stage::{Staged, Stat, hash_file, lstat, place, stage};
pub(crate) use tombstone::{DeleteGuard, entity, holding};

/// A revision holds at most this many mutations (C18).
const MAX_MUTATIONS: usize = 1_000;

/// The kinds of `pending` row capture owns.
pub(crate) const CAPTURE_KINDS: [PendingKind; 4] = [
    PendingKind::Unreadable,
    PendingKind::Changing,
    PendingKind::Unsupported,
    PendingKind::InvalidTable,
];

/// Which paths one capture pass looks at.
pub(crate) enum Scope<'a> {
    /// Every file under the root, every file and document the ledger thinks
    /// is on disk, and these hints.
    All(&'a BTreeSet<RelPath>),
    /// These hints: a hinted directory is walked, and a hinted directory or
    /// missing path is checked with every known path below it (M4.2).
    Paths(&'a BTreeSet<RelPath>),
}

/// What one capture pass did.
#[derive(Debug, Default)]
pub(crate) struct Pass {
    /// Revisions recorded.
    pub recorded: usize,
    /// Files whose content was read.
    pub hashed: usize,
    /// Paths that changed while they were read, or whose store was busy,
    /// to capture again.
    pub retry: Vec<RelPath>,
    /// The pass looked at what its scope covers: false when the root could
    /// not be listed, and nothing was known (M6.2 review).
    pub complete: bool,
}

/// A local change capture found, with the index entry to store once its
/// revision is recorded (`None` removes the entry). A document's entry is
/// stored once every one of its changes is recorded.
struct Found {
    mutation: Mutation,
    path: RelPath,
    entry: Option<Entry>,
    document: bool,
}

/// What looking at one path came to.
enum Examined {
    /// Nothing to record. The path has no problem.
    Clean,
    Change(Box<Found>),
    /// A document's cell changes, and its entry once they are recorded.
    Document {
        mutations: Vec<Mutation>,
        entry: Option<Entry>,
    },
    /// A problem, reported at `path` (the path or the ancestor at fault).
    Problem {
        path: String,
        kind: PendingKind,
        detail: String,
    },
    /// Over `max_size`: left alone.
    Skipped,
    /// A document whose store is busy: looked at again on a later pass.
    Retry,
}

/// Runs one capture pass.
pub(crate) fn run(ctx: &mut Ctx<'_>, actor: &str, scope: &Scope<'_>) -> anyhow::Result<Pass> {
    let root = ctx.paths.root.clone();
    let now = ctx.clock.now_ms();
    let guard = ctx.guard;
    let adapters = ctx.adapters;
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
            let claims = |path: &RelPath| adapter_for(adapters, path).is_some();
            let walk = match scan::walk(&root, ctx.policy, &claims) {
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
                .chain(ctx.ledger.disk_docs()?)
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
        Scope::Paths(hints) => {
            let hinted = hints::expand(ctx, &root, hints)?;
            problems.extend(hinted.problems);
            hinted.observed
        }
    };

    // A hinted pass sees too little to judge a mass deletion: while the
    // guard holds, the absences it finds stay held for the full pass.
    let hold_absent =
        matches!(scope, Scope::Paths(_)) && !guard.confirmed && tombstone::holding(ctx.ledger)?;
    let mut pass = Pass::default();
    let mut found = Vec::new();
    let mut clean = Vec::new();
    let mut documents: BTreeMap<RelPath, Option<Entry>> = BTreeMap::new();
    for (path, seen) in observed {
        let adapter = adapter_for(adapters, &path);
        if (adapter.is_none() && ctx.policy.skips(&path, false)) || (hold_absent && seen.is_gone())
        {
            continue;
        }
        let examined = match adapter {
            Some(adapter) => document::examine(ctx, adapter, &path, seen, now, &mut pass.hashed)?,
            None => file::examine(ctx, &path, seen, now, &mut pass.hashed)?,
        };
        match examined {
            Examined::Clean => clean.push(path),
            Examined::Change(change) => {
                clean.push(path);
                found.push(*change);
            }
            Examined::Document { mutations, entry } => {
                found.extend(mutations.into_iter().map(|mutation| Found {
                    mutation,
                    path: path.clone(),
                    entry: None,
                    document: true,
                }));
                documents.insert(path.clone(), entry);
                clean.push(path);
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
            Examined::Retry => pass.retry.push(path),
            Examined::Skipped => {}
        }
    }
    let deletes = found
        .iter()
        .filter(|change| entity(&change.mutation))
        .count();
    let held = guard.holds(deletes, ctx.ledger)?.then_some(deletes);
    // A document with a tombstone held back keeps its old entry, so a later
    // pass finds the deletion again.
    let mut kept_back = BTreeSet::new();
    found.retain(|change| {
        let keep_back =
            entity(&change.mutation) && (held.is_some() || (hold_absent && change.document));
        if keep_back && change.document {
            kept_back.insert(change.path.clone());
        }
        !keep_back
    });
    for chunk in &revisions(ctx, found)? {
        let mutations = chunk.iter().map(|change| change.mutation.clone()).collect();
        let revision = seal(ctx.ledger.replica(), actor, now, mutations)?;
        if ctx.ledger.record_local(&revision)? {
            pass.recorded += 1;
        }
        ctx.hooks.crash(CrashPoint::AfterLocalRevision)?;
        for change in chunk.iter().filter(|change| !change.document) {
            set_entry(ctx, &change.path, change.entry.as_ref())?;
        }
    }
    for (path, entry) in &documents {
        if !kept_back.contains(path) {
            set_entry(ctx, path, entry.as_ref())?;
        }
    }
    tombstone::report(ctx, matches!(scope, Scope::All(_)), held, now)?;
    report(ctx, scope, &clean, &problems, now)?;
    pass.complete = true;
    Ok(pass)
}

/// Seals `mutations` into revisions of at most [`MAX_MUTATIONS`] each.
pub(crate) fn seal_all(
    replica: ReplicaId,
    actor: &str,
    now: i64,
    mutations: Vec<Mutation>,
) -> anyhow::Result<Vec<Revision>> {
    let mut out = Vec::new();
    let mut rest = mutations.into_iter().peekable();
    while rest.peek().is_some() {
        let chunk: Vec<Mutation> = rest.by_ref().take(MAX_MUTATIONS).collect();
        out.push(seal(replica, actor, now, chunk)?);
    }
    Ok(out)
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

fn set_entry(ctx: &mut Ctx<'_>, path: &RelPath, entry: Option<&Entry>) -> anyhow::Result<()> {
    match entry {
        Some(entry) => ctx.ledger.put_entry(path, entry),
        None => ctx.ledger.remove_entry(path),
    }
}
