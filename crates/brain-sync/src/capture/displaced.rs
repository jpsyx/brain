//! Step 6 of an install (plan unit M2.4): the file an install moved out of
//! the way is checked against the index. When it is not what capture last
//! saw, an editor wrote it after revalidation, and its content becomes a
//! local revision instead of being lost.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::bail;

use super::stage::{Staged, Stat, lstat, stage};
use crate::engine::Ctx;
use crate::ledger::{Blob, Entry};
use crate::model::{Mutation, RelPath, Revision, Target, Value, seal};
use crate::register::clamp_at;

/// The local revision `file`, displaced from `path`, must be recorded as,
/// when it holds content that is neither what `entry` describes nor
/// `installed`. Its blob is staged. Nothing is recorded here.
pub(crate) fn displaced(
    ctx: &mut Ctx<'_>,
    path: &RelPath,
    file: &Path,
    entry: Option<&Entry>,
    installed: &Value,
) -> anyhow::Result<Option<Revision>> {
    let Some(meta) = lstat(file)? else {
        return Ok(None);
    };
    if !meta.is_file() {
        bail!("{} is not a regular file", file.display());
    }
    let stat = Stat::of(&meta);
    if entry.is_some_and(|entry| stat.matches(entry)) {
        return Ok(None);
    }
    let (sha256, len) = match stage(ctx.paths, file, &meta, None)? {
        Staged::Done(sha256, len) => (sha256, len),
        other => bail!(
            "the displaced file {} could not be read: {other:?}",
            file.display()
        ),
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
    let value = Value::Blob { sha256, len };
    if entry.is_some_and(|entry| entry.sha256 == sha256) || value == *installed {
        return Ok(None);
    }
    let target = Target::File(path.clone());
    let now = ctx.clock.now_ms();
    let at = clamp_at(stat.mtime_ms(), ctx.ledger.newest_shown_at(&target)?, now);
    let mutation = Mutation {
        observed: ctx.ledger.shown(&target)?,
        target,
        value,
        at,
        mtime_ms: Some(stat.mtime_ms()),
        ext: BTreeMap::new(),
    };
    Ok(Some(seal(
        ctx.ledger.replica(),
        ctx.actor,
        now,
        vec![mutation],
    )?))
}
