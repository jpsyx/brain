//! The materialize pump (design 4.5, plan units M1.6, M2.4 and M2.5): fetch
//! and verify the winner's blob in the small or large download slot,
//! revalidate the path against the index, and install it by guarded
//! exchange (see `install`).
//!
//! Blobs are fetched lazily (design 4.5): only for a winner that must be
//! written, and never while a discover cycle runs, since the cycle may
//! supersede it. A download that does not match its digest is deleted and
//! tried again after the transfer backoff. A blob the remote lacks, or one
//! spoiled three times in a row, is parked: its paths get a `missing_object`
//! row and wait for the next discover cycle, while the other plans proceed.
//!
//! A path that cannot be installed (a directory, link or special file in the
//! way, a name that differs from another only by case, a filesystem without
//! atomic exchange, an install that fails) becomes a `pending` row; its
//! target stays dirty and is retried on the next step, without holding back
//! the other paths.

mod cases;
mod exchange;
mod install;
mod recover;

use std::collections::BTreeMap;
use std::fs;

use crate::capture::{Observed, Stat, hash_file, holding, observe, place};
use crate::config::Paths;
use crate::engine::Ctx;
use crate::layout;
use crate::ledger::{Blob, PendingKind};
use crate::model::{Digest, RelPath, Value};
use crate::publish::remove_if_present;
use crate::remote::JobId;
use crate::resolve::Plan;
use crate::staging;
use crate::testing::{CrashPoint, Crashed};
use crate::transfer::{Poll, Slot};
use install::Outcome;

pub(crate) use recover::{recover, sweep};

/// The kinds of `pending` row a successful install clears.
const INSTALL_KINDS: [PendingKind; 6] = [
    PendingKind::Unreadable,
    PendingKind::MissingObject,
    PendingKind::Changing,
    PendingKind::Unsupported,
    PendingKind::NoExchange,
    PendingKind::Protected,
];

/// The materialize pump's downloads: one small and one large at a time.
#[derive(Default)]
pub(crate) struct Materializer {
    small: Option<(JobId, Digest)>,
    large: Option<(JobId, Digest)>,
    /// Plans of the last pump whose download could not start: its slot was
    /// busy, the blob waits after a failed download, or a discover cycle
    /// runs.
    waiting: usize,
    /// Blobs that will not download in this discover cycle, and why.
    parked: BTreeMap<Digest, String>,
    /// Spoiled downloads of each blob in a row.
    mismatches: BTreeMap<Digest, u32>,
}

/// A blob spoiled this many times in a row is parked.
const MAX_MISMATCHES: u32 = 3;

/// What one pump call did.
#[derive(Default)]
pub(crate) struct Applied {
    /// Paths installed or removed.
    pub applied: Vec<RelPath>,
    /// Paths that changed since capture last saw them: capture them first.
    pub hints: Vec<RelPath>,
}

impl Materializer {
    /// No download runs and no plan waits for one.
    pub const fn idle(&self) -> bool {
        self.small.is_none() && self.large.is_none() && self.waiting == 0
    }

    /// A discover cycle starts: parked blobs are tried again.
    pub fn unpark(&mut self) {
        self.parked.clear();
    }

    /// Harvests finished downloads, and when `install` is set installs every
    /// plan whose blob is staged and whose path still matches the index.
    /// Downloads start only when `fetch` is set.
    pub fn pump(
        &mut self,
        ctx: &mut Ctx<'_>,
        plans: &[Plan],
        install: bool,
        fetch: bool,
    ) -> anyhow::Result<Applied> {
        self.harvest(ctx)?;
        self.waiting = 0;
        let mut done = Applied::default();
        if !install {
            return Ok(done);
        }
        let now = ctx.clock.now_ms();
        let held = holding(ctx.ledger)?;
        let mut needs = needs(plans);
        let mut names = cases::Listings::default();
        for plan in plans {
            if install::protected(&plan.path) {
                ctx.ledger.set_pending(
                    plan.path.as_str(),
                    PendingKind::Protected,
                    "an editor has this file open",
                    now,
                )?;
                continue;
            }
            let present = match check(ctx, plan, held, &mut names)? {
                Check::Install { present } => present,
                Check::Hint => {
                    done.hints.push(plan.path.clone());
                    continue;
                }
                Check::Wait => continue,
                Check::Problem { path, kind, detail } => {
                    ctx.ledger.set_pending(&path, kind, &detail, now)?;
                    continue;
                }
            };
            if let Value::Blob { sha256, len } = &plan.winner.value {
                if !staged(ctx, sha256)? {
                    if let Some(why) = self.parked.get(sha256) {
                        ctx.ledger.set_pending(
                            plan.path.as_str(),
                            PendingKind::MissingObject,
                            why,
                            now,
                        )?;
                    } else if fetch {
                        self.fetch(ctx, *sha256, *len, &plan.path)?;
                    } else {
                        self.waiting += 1;
                    }
                    continue;
                }
            }
            match install::install(ctx, plan, present) {
                Ok(Outcome::Applied) => {
                    ctx.ledger
                        .clear_pending(plan.path.as_str(), &INSTALL_KINDS)?;
                    release(ctx, &plan.winner.value, &mut needs)?;
                    names.added(&ctx.paths.root, &plan.path);
                    done.applied.push(plan.path.clone());
                }
                Ok(Outcome::Hint) => done.hints.push(plan.path.clone()),
                Ok(Outcome::Deferred) => {}
                Err(error) if error.is::<Crashed>() => return Err(error),
                Err(error) => {
                    ctx.ledger.set_pending(
                        plan.path.as_str(),
                        PendingKind::Unreadable,
                        &format!("{error:#}"),
                        now,
                    )?;
                }
            }
        }
        Ok(done)
    }

    /// Starts downloading a winner's blob in its slot, unless that slot is
    /// busy or the blob waits after a failed download.
    fn fetch(
        &mut self,
        ctx: &mut Ctx<'_>,
        digest: Digest,
        len: u64,
        path: &RelPath,
    ) -> anyhow::Result<()> {
        let (lane, slot) = if ctx.transfers.is_large(len) {
            (&mut self.large, Slot::LargeDown)
        } else {
            (&mut self.small, Slot::SmallDown)
        };
        if lane.is_some_and(|(_, running)| running == digest) {
            return Ok(());
        }
        let key = layout::object(&digest);
        let part = part_file(ctx.paths, &digest);
        let started = if lane.is_none() && ctx.transfers.may_start(&key, ctx.clock.now_ms()) {
            ctx.transfers.start(
                ctx.remote,
                slot,
                path.as_str().to_owned(),
                Some(len),
                |remote| remote.start_get(&key, &part),
            )?
        } else {
            None
        };
        match started {
            Some(job) => *lane = Some((job, digest)),
            None => self.waiting += 1,
        }
        Ok(())
    }

    /// Verifies and stages every finished download. A download that does
    /// not match its digest is deleted and waits before it is tried again,
    /// and so does a failed one; a blob spoiled [`MAX_MISMATCHES`] times in a
    /// row, or absent from the remote, is parked.
    fn harvest(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let now = ctx.clock.now_ms();
        let mut first_error = None;
        for lane in [&mut self.small, &mut self.large] {
            let Some((job, digest)) = lane.take() else {
                continue;
            };
            let key = layout::object(&digest);
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => *lane = Some((job, digest)),
                Poll::Done => match crash_then_stage(ctx, &digest) {
                    Ok(true) => {
                        ctx.transfers.succeeded([key.as_str()]);
                        self.mismatches.remove(&digest);
                    }
                    Ok(false) => {
                        let spoiled = self.mismatches.entry(digest).or_default();
                        *spoiled += 1;
                        if *spoiled >= MAX_MISMATCHES {
                            self.mismatches.remove(&digest);
                            self.parked.insert(
                                digest,
                                format!(
                                    "{MAX_MISMATCHES} downloads of blob {digest} in a row did not match its digest"
                                ),
                            );
                        } else {
                            ctx.transfers.failed([key.as_str()], now);
                        }
                    }
                    Err(error) if error.is::<Crashed>() => return Err(error),
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                },
                Poll::Failed(_) => {
                    remove_if_present(&part_file(ctx.paths, &digest))?;
                    if matches!(ctx.remote.stat(&key), Ok(None)) {
                        self.parked
                            .insert(digest, format!("blob {digest} is missing from the remote"));
                    } else {
                        ctx.transfers.failed([key.as_str()], now);
                    }
                }
                Poll::Lost => {}
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

/// How many of `plans` write each blob.
fn needs(plans: &[Plan]) -> BTreeMap<Digest, usize> {
    let mut out = BTreeMap::new();
    for plan in plans {
        if let Value::Blob { sha256, .. } = plan.winner.value {
            *out.entry(sha256).or_default() += 1;
        }
    }
    out
}

/// An installed blob's staged copy is dropped once no other plan of this
/// pump writes it and the remote holds it, so it can be fetched again.
fn release(
    ctx: &mut Ctx<'_>,
    value: &Value,
    needs: &mut BTreeMap<Digest, usize>,
) -> anyhow::Result<()> {
    let Value::Blob { sha256, .. } = value else {
        return Ok(());
    };
    let left = needs.get_mut(sha256).map_or(0, |left| {
        *left = left.saturating_sub(1);
        *left
    });
    if left == 0 && ctx.ledger.blob(*sha256)?.is_some_and(|blob| blob.remote) {
        staging::unstage(ctx.ledger, ctx.paths, *sha256)?;
    }
    Ok(())
}

fn part_file(paths: &Paths, digest: &Digest) -> std::path::PathBuf {
    paths.scratch.join(format!("{digest}.part"))
}

/// [`stage_download`], after the test hook that crashes before it.
fn crash_then_stage(ctx: &mut Ctx<'_>, digest: &Digest) -> anyhow::Result<bool> {
    ctx.hooks.crash(CrashPoint::AfterBlobGet)?;
    stage_download(ctx, digest)
}

/// Verifies a finished download and stages it. False when its bytes do not
/// match the digest: the file is deleted.
fn stage_download(ctx: &mut Ctx<'_>, digest: &Digest) -> anyhow::Result<bool> {
    let part = part_file(ctx.paths, digest);
    let (actual, len) = hash_file(&part)?;
    if actual != *digest {
        remove_if_present(&part)?;
        return Ok(false);
    }
    place(ctx.paths, &part, digest)?;
    ctx.ledger.put_blob(
        *digest,
        &Blob {
            len,
            staged: true,
            remote: true,
        },
    )?;
    Ok(true)
}

/// True when a staged copy of the blob exists.
fn staged(ctx: &Ctx<'_>, digest: &Digest) -> anyhow::Result<bool> {
    Ok(ctx.ledger.blob(*digest)?.is_some_and(|blob| blob.staged)
        && fs::metadata(ctx.paths.staged(digest)).is_ok_and(|meta| meta.is_file()))
}

/// What to do with one plan before its blob is fetched.
enum Check {
    /// The path is as capture last saw it. `present` when a file is there.
    Install { present: bool },
    /// The path changed since capture last saw it: capture it first.
    Hint,
    /// The path changed, but capture already reports it cannot read it.
    Wait,
    Problem {
        path: String,
        kind: PendingKind,
        detail: String,
    },
}

/// Revalidates the plan's path against the index, without following a
/// link: absent with no entry, or a regular file whose stat matches its
/// entry. For a deletion, a directory or a blocked path counts as absent.
/// While the delete guard holds (`held`), an absent path with an entry is a
/// held deletion, not a change for capture: the winner is newer than that
/// unconfirmed absence and is installed over it.
fn check(
    ctx: &Ctx<'_>,
    plan: &Plan,
    held: bool,
    names: &mut cases::Listings,
) -> anyhow::Result<Check> {
    let root = &ctx.paths.root;
    let path = &plan.path;
    let problem = |at: &str, kind, detail: String| {
        Ok(Check::Problem {
            path: at.to_owned(),
            kind,
            detail,
        })
    };
    let deleting = plan.winner.value == Value::Deleted;
    let seen = observe(root, path);
    let present = match seen {
        Observed::File(meta) => Some(meta),
        Observed::Absent => None,
        Observed::Dir | Observed::Blocked { .. } if deleting => None,
        Observed::Dir => {
            return problem(
                path.as_str(),
                PendingKind::Unsupported,
                "a directory is where this file goes".to_owned(),
            );
        }
        Observed::Blocked { at } => {
            return problem(
                path.as_str(),
                PendingKind::Unsupported,
                format!("{at} is a file, not a directory"),
            );
        }
        Observed::Unsupported { at, detail } => {
            return problem(at.as_str(), PendingKind::Unsupported, detail);
        }
        Observed::Unreadable(detail) => {
            return problem(path.as_str(), PendingKind::Unreadable, detail);
        }
    };
    if let Some(other) = names.alias(root, path) {
        return problem(
            path.as_str(),
            PendingKind::Unsupported,
            format!("{other} in the same directory differs from it only by case"),
        );
    }
    let entry = ctx.ledger.entry(path)?;
    Ok(match (present, entry) {
        (None, None) => Check::Install { present: false },
        (None, Some(_)) if held => Check::Install { present: false },
        (Some(meta), Some(entry)) if Stat::of(&meta).matches(&entry) => {
            Check::Install { present: true }
        }
        (Some(_), _) if unreadable(ctx, path)? => Check::Wait,
        _ => Check::Hint,
    })
}

/// True when capture reports the path as unreadable or unsupported.
fn unreadable(ctx: &Ctx<'_>, path: &RelPath) -> anyhow::Result<bool> {
    Ok(ctx
        .ledger
        .pending_at(path.as_str())?
        .iter()
        .any(|kind| matches!(kind, PendingKind::Unreadable | PendingKind::Unsupported)))
}
