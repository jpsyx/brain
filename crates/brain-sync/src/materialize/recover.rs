//! Recovery of interrupted installs (plan unit M2.4): each apply journal row
//! is finished or undone from what its install path holds. Runs when the
//! engine opens, and at the start of a step that finds rows a failed step
//! left, before capture looks at their paths.
//! At open, files in the install and displaced directories that no row
//! names are moved to the quarantine folder, never deleted: one may be a
//! displaced file whose row a power cut took (final review I3).

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};

use super::settle::{abandon, settle};
use crate::capture::lstat;
use crate::engine::Ctx;
use crate::ledger::{Apply, ApplyState, Entry, PendingKind};
use crate::model::{RelPath, Value};
use crate::testing::Crashed;

/// Recovers every journal row, then every journaled document write. A row
/// that cannot be recovered stays, and its path gets an `unreadable` row.
/// Returns the paths whose install it finished (M5.6), so they are reported
/// as applied.
pub(crate) fn recover(ctx: &mut Ctx<'_>) -> anyhow::Result<Vec<RelPath>> {
    let finished = install_rows(ctx)?;
    super::document::recover(ctx)?;
    Ok(finished)
}

fn install_rows(ctx: &mut Ctx<'_>) -> anyhow::Result<Vec<RelPath>> {
    let mut finished = Vec::new();
    for apply in ctx.ledger.applies()? {
        match recover_one(ctx, &apply) {
            Ok(true) => finished.push(apply.path.clone()),
            Ok(false) => {}
            Err(error) if error.is::<Crashed>() => return Err(error),
            Err(error) => {
                let now = ctx.clock.now_ms();
                ctx.ledger.set_pending(
                    apply.path.as_str(),
                    PendingKind::Unreadable,
                    &format!("recovering an interrupted install: {error:#}"),
                    now,
                )?;
            }
        }
    }
    Ok(finished)
}

/// Moves the files in the install and displaced directories that no
/// journal row names to the quarantine folder, as `<ms>-<name>`.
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
                quarantine(ctx, &entry.path())?;
            }
        }
    }
    Ok(())
}

fn quarantine(ctx: &Ctx<'_>, file: &Path) -> anyhow::Result<()> {
    let dir = &ctx.paths.quarantine;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = file.file_name().context("a staging file has no name")?;
    let kept = dir.join(format!("{}-{}", ctx.clock.now_ms(), name.to_string_lossy()));
    fs::rename(file, &kept)
        .with_context(|| format!("keeping {} as {}", file.display(), kept.display()))
}

/// Finishes or undoes one row; true when it finished the install.
fn recover_one(ctx: &mut Ctx<'_>, apply: &Apply) -> anyhow::Result<bool> {
    let staging = apply.install.parent();
    if staging != Some(ctx.paths.install.as_path())
        && staging != Some(ctx.paths.displaced.as_path())
    {
        bail!(
            "the journal names {}, outside the staging directory",
            apply.install.display()
        );
    }
    // Only this engine's rename puts anything at the install path, and only
    // the swap takes the prepared file away from it.
    let swapped = match apply.state {
        ApplyState::Prepared => inode(&apply.install)? != Some(apply.inode),
        ApplyState::Removing => lstat(&apply.install)?.is_some(),
    };
    if !swapped {
        abandon(ctx, apply)?;
        return Ok(false);
    }
    let (value, entry) = installed(ctx, apply)?;
    settle(ctx, apply, &value, entry.as_ref())?;
    Ok(true)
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
        .with_context(|| {
            format!(
                "the ledger has no revision {} for {}",
                apply.rev, apply.path
            )
        })?;
    let Value::Blob { sha256, len } = value else {
        bail!(
            "revision {} does not write a file at {}",
            apply.rev,
            apply.path
        );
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
