//! Installing one winner by guarded exchange (plan unit M2.4, design 4.5).
//! The pump has revalidated the path (step 2). This module prepares the
//! install file (3), journals it (4), swaps it in (5), checks what was
//! displaced (6), and commits (7). A deletion moves the file aside the same
//! way. The displaced file is unlinked only after the ledger commits.

use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, SystemTime};

use anyhow::{Context, bail};

use super::exchange::{Moved, open_dir, open_parent, swap, sync_dir};
use crate::capture::{Stat, displaced, lstat};
use crate::engine::Ctx;
use crate::ledger::{Apply, ApplyState, Entry, PendingKind};
use crate::model::{Digest, RelPath, Value};
use crate::publish::remove_if_present;
use crate::resolve::Plan;
use crate::testing::CrashPoint;

/// What installing one plan came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The winner is on disk and in the ledger.
    Applied,
    /// The path changed under the install: capture it first.
    Hint,
    /// The install cannot happen now. A `pending` row says why.
    Deferred,
}

/// True when an editor protects the path (design 4.9). Nothing does until
/// M5.8.
pub(super) const fn protected(_path: &RelPath) -> bool {
    false
}

/// Installs the plan's winner. `present` when a regular file matching the
/// path's entry is there.
pub(super) fn install(ctx: &mut Ctx<'_>, plan: &Plan, present: bool) -> anyhow::Result<Outcome> {
    match &plan.winner.value {
        Value::Blob { sha256, .. } => replace(ctx, plan, *sha256, present),
        Value::Deleted if present => remove(ctx, plan),
        Value::Deleted => {
            ctx.ledger
                .finish_apply(&plan.path, &Value::Deleted, None, None)?;
            Ok(Outcome::Applied)
        }
        other => bail!("a file cannot hold {other:?}"),
    }
}

/// Swaps a clone of the staged blob in: `EXCHANGE` over a present file,
/// `NOREPLACE` where none is.
fn replace(
    ctx: &mut Ctx<'_>,
    plan: &Plan,
    sha256: Digest,
    present: bool,
) -> anyhow::Result<Outcome> {
    let name = fresh_name();
    let install = ctx.paths.install.join(&name);
    let mtime_ms = plan.mtime_ms.unwrap_or(plan.winner.at);
    let entry = match prepare(&ctx.paths.staged(&sha256), &install, mtime_ms) {
        Ok(stat) => stat.entry(sha256),
        Err(error) => {
            let _ = fs::remove_file(&install);
            return Err(error.context(format!("preparing the install of {}", plan.path)));
        }
    };
    let apply = Apply {
        path: plan.path.clone(),
        rev: plan.winner.rev,
        install,
        inode: entry.inode,
        state: ApplyState::Prepared,
        started: ctx.clock.now_ms(),
        prior: if present {
            ctx.ledger.entry(&plan.path)?
        } else {
            None
        },
    };
    journal(ctx, &apply)?;
    let unsupported = before_swap(ctx, &apply.path);
    let moved = (|| {
        let Some((parent, leaf)) = open_parent(&ctx.paths.root, &apply.path, !present)? else {
            return Ok(Moved::Missing);
        };
        if unsupported {
            return Ok(Moved::Unsupported);
        }
        swap(&open_dir(&ctx.paths.install)?, &name, &parent, &leaf, present)
    })();
    swapped(ctx, &apply, &plan.winner.value, Some(&entry), moved)
}

/// Moves the file at the path aside to `<staging>/displaced/`.
fn remove(ctx: &mut Ctx<'_>, plan: &Plan) -> anyhow::Result<Outcome> {
    let full = plan.path.under(&ctx.paths.root);
    let Some(meta) = lstat(&full)? else {
        return Ok(Outcome::Hint);
    };
    let name = fresh_name();
    let apply = Apply {
        path: plan.path.clone(),
        rev: plan.winner.rev,
        install: ctx.paths.displaced.join(&name),
        inode: Stat::of(&meta).inode,
        state: ApplyState::Removing,
        started: ctx.clock.now_ms(),
        prior: ctx.ledger.entry(&plan.path)?,
    };
    journal(ctx, &apply)?;
    let unsupported = before_swap(ctx, &apply.path);
    let moved = (|| {
        let Some((parent, leaf)) = open_parent(&ctx.paths.root, &apply.path, false)? else {
            return Ok(Moved::Missing);
        };
        if unsupported {
            return Ok(Moved::Unsupported);
        }
        swap(&parent, &leaf, &open_dir(&ctx.paths.displaced)?, &name, false)
    })();
    swapped(ctx, &apply, &Value::Deleted, None, moved)
}

/// Step 4: the journal row, committed before anything moves.
fn journal(ctx: &mut Ctx<'_>, apply: &Apply) -> anyhow::Result<()> {
    if let Err(error) = ctx.ledger.begin_apply(apply) {
        if apply.state == ApplyState::Prepared {
            let _ = fs::remove_file(&apply.install);
        }
        return Err(error);
    }
    ctx.hooks.crash(CrashPoint::AfterApplyJournal)?;
    Ok(())
}

/// Runs the test hooks due between revalidation and the swap. True when the
/// swap must report that it is not supported.
fn before_swap(ctx: &mut Ctx<'_>, path: &RelPath) -> bool {
    if let Some(hook) = ctx.hooks.after_revalidate.as_mut() {
        hook(&path.under(&ctx.paths.root));
    }
    ctx.hooks.swap_unsupported
}

/// Step 5's result: on a swap, steps 6 and 7. Otherwise the install file and
/// the journal row are removed, and the target is left as it was.
fn swapped(
    ctx: &mut Ctx<'_>,
    apply: &Apply,
    value: &Value,
    entry: Option<&Entry>,
    moved: anyhow::Result<Moved>,
) -> anyhow::Result<Outcome> {
    let outcome = match moved {
        Ok(Moved::Done) => {
            ctx.hooks.crash(CrashPoint::AfterSwap)?;
            return settle(ctx, apply, value, entry);
        }
        Ok(Moved::Exists | Moved::Missing) => Outcome::Hint,
        Ok(Moved::Unsupported) => {
            let now = ctx.clock.now_ms();
            ctx.ledger.set_pending(
                apply.path.as_str(),
                PendingKind::NoExchange,
                "this filesystem cannot swap files atomically, so the file was not replaced",
                now,
            )?;
            Outcome::Deferred
        }
        Err(error) => {
            abandon(ctx, apply)?;
            return Err(error.context(format!("installing {}", apply.path)));
        }
    };
    abandon(ctx, apply)?;
    Ok(outcome)
}

/// Steps 6 and 7, after a swap: a displaced file that differs from the
/// journaled step-2 fingerprint becomes a local revision, the directories
/// are flushed, the ledger commits, and then the displaced file is
/// unlinked. Recovery runs this too.
pub(super) fn settle(
    ctx: &mut Ctx<'_>,
    apply: &Apply,
    value: &Value,
    entry: Option<&Entry>,
) -> anyhow::Result<Outcome> {
    if lstat(&apply.install)?.is_some_and(|meta| !meta.is_file()) {
        put_back(ctx, apply)?;
        return Ok(Outcome::Hint);
    }
    let edit = displaced(
        ctx,
        &apply.path,
        &apply.install,
        apply.prior.as_ref(),
        value,
    )?;
    if let Some((parent, _)) = open_parent(&ctx.paths.root, &apply.path, false)? {
        sync_dir(&parent)?;
    }
    if let Some(staging) = apply.install.parent() {
        sync_dir(&open_dir(staging)?)?;
    }
    ctx.ledger
        .finish_apply(&apply.path, value, entry, edit.as_ref())?;
    ctx.hooks.crash(CrashPoint::AfterApplyCommit)?;
    remove_if_present(&apply.install)?;
    if apply.state == ApplyState::Removing {
        prune(&ctx.paths.root, &apply.path.under(&ctx.paths.root));
    }
    Ok(Outcome::Applied)
}

/// Removes an install that did not swap: the install file, then the
/// journal row.
pub(super) fn abandon(ctx: &mut Ctx<'_>, apply: &Apply) -> anyhow::Result<()> {
    if apply.state == ApplyState::Prepared {
        remove_if_present(&apply.install)?;
    }
    ctx.ledger.drop_apply(&apply.path)
}

/// A directory or link was swapped out of the path in the instant after
/// revalidation. It goes back where it was, and the install is abandoned.
fn put_back(ctx: &mut Ctx<'_>, apply: &Apply) -> anyhow::Result<()> {
    let back = (|| {
        let parent = open_parent(&ctx.paths.root, &apply.path, false)?;
        let (Some((parent, leaf)), Some(staging), Some(name)) = (
            parent,
            apply.install.parent(),
            apply.install.file_name().and_then(|name| name.to_str()),
        ) else {
            bail!("its directory is gone");
        };
        let exchange = apply.state == ApplyState::Prepared;
        swap(&open_dir(staging)?, name, &parent, &leaf, exchange)
    })();
    match back {
        Ok(Moved::Done) => abandon(ctx, apply),
        Ok(moved) => bail!(
            "{} was moved to {} and could not be put back: {moved:?}",
            apply.path,
            apply.install.display()
        ),
        Err(error) => Err(error.context(format!(
            "{} was moved to {} and could not be put back",
            apply.path,
            apply.install.display()
        ))),
    }
}

/// Step 3: clones the staged blob to `install`, sets its modification time,
/// flushes it, and returns its stat.
fn prepare(staged: &Path, install: &Path, mtime_ms: i64) -> anyhow::Result<Stat> {
    fs::copy(staged, install)?;
    let ms = u64::try_from(mtime_ms).unwrap_or(0);
    // Read-only is enough to set the time of a file this process owns, and
    // the clone keeps the staged blob's mode, which may be read-only.
    let file = File::open(install)?;
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(ms))?;
    file.sync_all()?;
    let meta = lstat(install)?.context("the install file vanished")?;
    Ok(Stat::of(&meta))
}

fn fresh_name() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Removes the parent directories of `removed` while they are empty, stopping
/// at `root`.
fn prune(root: &Path, removed: &Path) {
    let mut dir = removed.parent();
    while let Some(current) = dir {
        if current == root || !current.starts_with(root) || fs::remove_dir(current).is_err() {
            break;
        }
        dir = current.parent();
    }
}
