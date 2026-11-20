//! Steps 6 and 7 of an install (plan unit M2.4), after its swap: check what
//! the swap displaced, flush the directories, commit, and only then unlink
//! the displaced file. The pump settles a group of installs with one drive
//! flush (see `install`); recovery settles one journal row at a time.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::bail;

use super::exchange::{Moved, flush_drive, fsync_dir, open_dir, open_parent, swap};
use super::install::Outcome;
use crate::capture::{displaced, lstat};
use crate::engine::Ctx;
use crate::ledger::{Apply, ApplyState, Entry};
use crate::model::{Revision, Value};
use crate::publish::remove_if_present;
use crate::testing::CrashPoint;

/// One swapped install, checked and ready to commit.
pub(super) struct Checked<'a> {
    pub apply: &'a Apply,
    pub value: &'a Value,
    pub entry: Option<&'a Entry>,
    /// The edit an editor made between revalidation and the swap.
    pub edit: Option<Revision>,
}

/// Step 6: a directory or link swapped out of the path is put back
/// (`None`: the install is abandoned). Otherwise a displaced file that
/// differs from the journaled step-2 fingerprint becomes a local revision.
pub(super) fn check<'a>(
    ctx: &mut Ctx<'_>,
    apply: &'a Apply,
    value: &'a Value,
    entry: Option<&'a Entry>,
) -> anyhow::Result<Option<Checked<'a>>> {
    if lstat(&apply.install)?.is_some_and(|meta| !meta.is_file()) {
        put_back(ctx, apply)?;
        return Ok(None);
    }
    let edit = displaced(
        ctx,
        &apply.path,
        &apply.install,
        apply.prior.as_ref(),
        value,
    )?;
    Ok(Some(Checked {
        apply,
        value,
        entry,
        edit,
    }))
}

/// Step 7, first half: every target's parent directory and staging
/// directory is flushed to the drive, then the drive is flushed once, as one
/// `F_FULLFSYNC` per directory would.
pub(super) fn flush(ctx: &Ctx<'_>, applies: &[&Apply]) -> anyhow::Result<()> {
    if applies.is_empty() {
        return Ok(());
    }
    let mut staging: BTreeSet<PathBuf> = BTreeSet::new();
    let mut last = None;
    for apply in applies {
        if let Some((parent, _)) = open_parent(&ctx.paths.root, &apply.path, false)? {
            fsync_dir(&parent)?;
            last = Some(parent);
        }
        if let Some(dir) = apply.install.parent() {
            staging.insert(dir.to_path_buf());
        }
    }
    for dir in staging {
        let dir = open_dir(&dir)?;
        fsync_dir(&dir)?;
        last = Some(dir);
    }
    if let Some(dir) = last {
        flush_drive(&dir)?;
    }
    Ok(())
}

/// Step 7, second half: the ledger commits the install, then the displaced
/// file is unlinked.
pub(super) fn commit(ctx: &mut Ctx<'_>, checked: &Checked<'_>) -> anyhow::Result<Outcome> {
    let apply = checked.apply;
    ctx.ledger.finish_apply(
        &apply.path,
        checked.value,
        checked.entry,
        checked.edit.as_ref(),
    )?;
    ctx.hooks.crash(CrashPoint::AfterApplyCommit)?;
    remove_if_present(&apply.install)?;
    if apply.state == ApplyState::Removing {
        prune(&ctx.paths.root, &apply.path.under(&ctx.paths.root));
    }
    Ok(Outcome::Applied)
}

/// Steps 6 and 7 for one journal row. Recovery runs this.
pub(super) fn settle(
    ctx: &mut Ctx<'_>,
    apply: &Apply,
    value: &Value,
    entry: Option<&Entry>,
) -> anyhow::Result<Outcome> {
    let Some(checked) = check(ctx, apply, value, entry)? else {
        return Ok(Outcome::Hint);
    };
    flush(ctx, &[apply])?;
    commit(ctx, &checked)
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
