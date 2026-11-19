//! Installing one winner: a blob is cloned from staging, given its
//! modification time and renamed over the path. A deletion removes the file,
//! when one is there, and then every parent directory that became empty, up
//! to the root.

use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, SystemTime};

use anyhow::{Context, bail};

use crate::capture::{Stat, lstat};
use crate::engine::Ctx;
use crate::model::Value;
use crate::publish::remove_if_present;
use crate::resolve::Plan;

/// Installs the plan's winner. `present` when a regular file is at the path.
pub(super) fn install(ctx: &mut Ctx<'_>, plan: &Plan, present: bool) -> anyhow::Result<()> {
    let full = plan.path.under(&ctx.paths.root);
    match &plan.winner.value {
        Value::Blob { sha256, .. } => {
            let temp = ctx.paths.scratch_file("install");
            // The entry is the temp file's stat, taken before the rename moves
            // it into place: a stat of the path afterwards could describe an
            // editor's save made in between, which capture must still see.
            let written = fs::copy(ctx.paths.staged(sha256), &temp)
                .map_err(anyhow::Error::from)
                .and_then(|_| set_mtime(&temp, plan.mtime_ms.unwrap_or(plan.winner.at)))
                .and_then(|()| {
                    let meta = lstat(&temp)?.context("the install file vanished")?;
                    if let Some(parent) = full.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::rename(&temp, &full)?;
                    Ok(Stat::of(&meta))
                });
            let stat = match written {
                Ok(stat) => stat,
                Err(error) => {
                    let _ = fs::remove_file(&temp);
                    return Err(error.context(format!("installing {}", plan.path)));
                }
            };
            let entry = stat.entry(*sha256);
            ctx.ledger
                .materialized_file(&plan.path, &plan.winner.value, Some(&entry))
        }
        Value::Deleted => {
            if present {
                remove_if_present(&full)?;
                prune(&ctx.paths.root, &full);
            }
            ctx.ledger
                .materialized_file(&plan.path, &Value::Deleted, None)
        }
        other => bail!("a file cannot hold {other:?}"),
    }
}

fn set_mtime(path: &Path, mtime_ms: i64) -> anyhow::Result<()> {
    let ms = u64::try_from(mtime_ms).unwrap_or(0);
    File::options()
        .write(true)
        .open(path)?
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(ms))?;
    Ok(())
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
