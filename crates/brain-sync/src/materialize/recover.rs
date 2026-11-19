//! Recovery of interrupted installs (plan unit M2.4): each apply journal row
//! is finished or undone from where its inode is found. Runs when the
//! engine opens, and before a pump that finds rows left by a failed step.
//! At open, files in the install and displaced directories that no row
//! names are leftovers and are removed.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};

use super::install::{abandon, settle};
use crate::capture::{displaced, lstat};
use crate::engine::Ctx;
use crate::ledger::{Apply, ApplyState, Entry, PendingKind};
use crate::model::Value;
use crate::publish::remove_if_present;
use crate::testing::Crashed;

/// Recovers every journal row. A row that cannot be recovered stays, and
/// its path gets an `unreadable` row.
pub(crate) fn recover(ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
    for apply in ctx.ledger.applies()? {
        if let Err(error) = recover_one(ctx, &apply) {
            if error.is::<Crashed>() {
                return Err(error);
            }
            let now = ctx.clock.now_ms();
            ctx.ledger.set_pending(
                apply.path.as_str(),
                PendingKind::Unreadable,
                &format!("recovering an interrupted install: {error:#}"),
                now,
            )?;
        }
    }
    Ok(())
}

/// Removes the files in the install and displaced directories that no
/// journal row names.
pub(crate) fn sweep(ctx: &Ctx<'_>) -> anyhow::Result<()> {
    let kept: BTreeSet<PathBuf> = ctx
        .ledger
        .applies()?
        .into_iter()
        .map(|apply| apply.install)
        .collect();
    for dir in [&ctx.paths.install, &ctx.paths.displaced] {
        for entry in fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))? {
            let entry = entry?;
            if entry.file_type()?.is_file() && !kept.contains(&entry.path()) {
                remove_if_present(&entry.path())?;
            }
        }
    }
    Ok(())
}

fn recover_one(ctx: &mut Ctx<'_>, apply: &Apply) -> anyhow::Result<()> {
    let staging = apply.install.parent();
    if staging != Some(ctx.paths.install.as_path()) && staging != Some(ctx.paths.displaced.as_path())
    {
        bail!(
            "the journal names {}, outside the staging directory",
            apply.install.display()
        );
    }
    let at_install = inode(&apply.install)? == Some(apply.inode);
    let at_target = inode(&apply.path.under(&ctx.paths.root))? == Some(apply.inode);
    let (swapped, unswapped) = match apply.state {
        ApplyState::Prepared => (at_target, at_install),
        ApplyState::Removing => (at_install, at_target),
    };
    if unswapped {
        return abandon(ctx, apply);
    }
    if swapped {
        let (value, entry) = installed(ctx, apply)?;
        settle(ctx, apply, &value, entry.as_ref())?;
        return Ok(());
    }
    // Neither: the target changed after the swap. What was displaced is kept
    // when it is an edit, and capture finds the target.
    if lstat(&apply.install)?.is_some_and(|meta| !meta.is_file()) {
        bail!(
            "{} is not a regular file; move it back to {} by hand",
            apply.install.display(),
            apply.path
        );
    }
    let known = ctx.ledger.entry(&apply.path)?;
    let edit = displaced(
        ctx,
        &apply.path,
        &apply.install,
        known.as_ref(),
        &Value::Deleted,
    )?;
    ctx.ledger.drop_apply(&apply.path, edit.as_ref())?;
    remove_if_present(&apply.install)
}

/// The value a swapped row installed, and the entry describing the file it
/// put at the path.
fn installed(ctx: &Ctx<'_>, apply: &Apply) -> anyhow::Result<(Value, Option<Entry>)> {
    if apply.state == ApplyState::Removing {
        return Ok((Value::Deleted, None));
    }
    let (value, mtime_ms) = ctx
        .ledger
        .mutation_file(&apply.path, apply.rev)?
        .with_context(|| format!("the ledger has no revision {} for {}", apply.rev, apply.path))?;
    let Value::Blob { sha256, len } = value else {
        bail!("revision {} does not write a file at {}", apply.rev, apply.path);
    };
    let entry = Entry {
        size: len,
        mtime_ns: mtime_ms.max(0).saturating_mul(1_000_000),
        inode: apply.inode,
        sha256,
    };
    Ok((value, Some(entry)))
}

fn inode(path: &Path) -> anyhow::Result<Option<u64>> {
    Ok(lstat(path)?.map(|meta| meta.ino()))
}
