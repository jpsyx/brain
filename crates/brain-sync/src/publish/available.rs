//! Re-staging a blob the publish pump needs (plan unit M2.5): a staged copy
//! that was lost is made again from a workspace file whose entry still
//! names the blob and whose stat still matches.

use crate::capture::{Staged, Stat, lstat, stage};
use crate::engine::Ctx;
use crate::ledger::Blob;
use crate::model::Digest;

/// True when a staged copy of `digest` exists, staging it again from a
/// workspace file whose entry still has that digest and whose stat still
/// matches when the copy was lost.
pub(crate) fn available(ctx: &mut Ctx<'_>, digest: Digest) -> anyhow::Result<bool> {
    let blob = ctx.ledger.blob(digest)?;
    if blob.is_some_and(|blob| blob.staged) && ctx.paths.staged(&digest).is_file() {
        return Ok(true);
    }
    for (path, entry) in ctx.ledger.entries_with(digest)? {
        let full = path.under(&ctx.paths.root);
        let Ok(Some(meta)) = lstat(&full) else {
            continue;
        };
        if !meta.is_file() || !Stat::of(&meta).matches(&entry) {
            continue;
        }
        if let Staged::Done(staged, len) = stage(ctx.paths, &full, &meta, None)? {
            if staged == digest {
                ctx.ledger.put_blob(
                    digest,
                    &Blob {
                        len,
                        staged: true,
                        remote: blob.is_some_and(|blob| blob.remote),
                    },
                )?;
                return Ok(true);
            }
        }
    }
    Ok(false)
}
