//! The materialize pump (design 4.5, plan units M1.6 and M2.4): fetch and
//! verify the winner's blob, revalidate the path against the index, and
//! install it by guarded exchange (see `install`).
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

use anyhow::bail;

use crate::capture::{Observed, Stat, hash_file, observe, place};
use crate::config::Paths;
use crate::engine::Ctx;
use crate::job::finished;
use crate::layout;
use crate::ledger::{Blob, PendingKind};
use crate::model::{Digest, RelPath, Value};
use crate::publish::remove_if_present;
use crate::remote::JobId;
use crate::resolve::Plan;
use crate::testing::Crashed;
use install::Outcome;

pub(crate) use recover::{recover, sweep};

/// The kinds of `pending` row a successful install clears.
const INSTALL_KINDS: [PendingKind; 5] = [
    PendingKind::Unreadable,
    PendingKind::Changing,
    PendingKind::Unsupported,
    PendingKind::NoExchange,
    PendingKind::Protected,
];

/// The materialize pump's downloads, one per blob.
#[derive(Default)]
pub(crate) struct Materializer {
    downloads: BTreeMap<Digest, JobId>,
}

/// What one pump call did.
#[derive(Default)]
pub(crate) struct Applied {
    /// Paths installed or removed.
    pub applied: Vec<RelPath>,
    /// Paths that changed since capture last saw them: capture them first.
    pub hints: Vec<RelPath>,
}

impl Materializer {
    pub fn in_flight(&self) -> usize {
        self.downloads.len()
    }

    /// Harvests finished downloads, and when `install` is set installs every
    /// plan whose blob is staged and whose path still matches the index.
    pub fn pump(
        &mut self,
        ctx: &mut Ctx<'_>,
        plans: &[Plan],
        install: bool,
    ) -> anyhow::Result<Applied> {
        self.harvest(ctx)?;
        let mut done = Applied::default();
        if !install {
            return Ok(done);
        }
        if !ctx.ledger.applies()?.is_empty() {
            recover(ctx)?;
        }
        let now = ctx.clock.now_ms();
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
            let present = match check(ctx, plan, &mut names)? {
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
            if let Value::Blob { sha256, .. } = &plan.winner.value {
                if !staged(ctx, sha256)? {
                    if !self.downloads.contains_key(sha256) {
                        let part = part_file(ctx.paths, sha256);
                        let job = ctx.remote.start_get(&layout::object(sha256), &part)?;
                        self.downloads.insert(*sha256, job);
                    }
                    continue;
                }
            }
            match install::install(ctx, plan, present) {
                Ok(Outcome::Applied) => {
                    ctx.ledger
                        .clear_pending(plan.path.as_str(), &INSTALL_KINDS)?;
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

    /// Verifies and stages every finished download. A digest mismatch deletes
    /// the file and is an error once the other downloads are harvested.
    fn harvest(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let mut first_error = None;
        for (digest, job) in std::mem::take(&mut self.downloads) {
            match finished(ctx.remote, job, "the blob download") {
                Ok(false) => {
                    self.downloads.insert(digest, job);
                }
                Ok(true) => {
                    if let Err(error) = stage_download(ctx, &digest) {
                        first_error.get_or_insert(error);
                    }
                }
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

fn part_file(paths: &Paths, digest: &Digest) -> std::path::PathBuf {
    paths.scratch.join(format!("{digest}.part"))
}

fn stage_download(ctx: &mut Ctx<'_>, digest: &Digest) -> anyhow::Result<()> {
    let part = part_file(ctx.paths, digest);
    let (actual, len) = hash_file(&part)?;
    if actual != *digest {
        remove_if_present(&part)?;
        bail!("the download of blob {digest} has digest {actual}");
    }
    place(ctx.paths, &part, digest)?;
    ctx.ledger.put_blob(
        *digest,
        &Blob {
            len,
            staged: true,
            remote: true,
        },
    )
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
fn check(ctx: &Ctx<'_>, plan: &Plan, names: &mut cases::Listings) -> anyhow::Result<Check> {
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
