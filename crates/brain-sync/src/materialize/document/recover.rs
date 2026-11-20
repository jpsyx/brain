//! Recovery of interrupted document writes (step 3 after a crash).

use super::write::finish;
use crate::capture::{Stat, lstat};
use crate::engine::Ctx;
use crate::ledger::{DocumentWrite, PendingKind};
use crate::table::adapter_for;
use crate::testing::Crashed;

/// Finishes or drops each journaled document write (step 3 after a crash):
/// a file whose fingerprint is still the journaled one was not written.
pub(in crate::materialize) fn recover(ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
    for write in ctx.ledger.document_writes()? {
        if let Err(error) = recover_one(ctx, &write) {
            if error.is::<Crashed>() {
                return Err(error);
            }
            let now = ctx.clock.now_ms();
            let detail = format!("recovering an interrupted table write: {error:#}");
            ctx.ledger
                .set_pending(write.path.as_str(), PendingKind::Unreadable, &detail, now)?;
            ctx.ledger.drop_document_write(&write.path)?;
        }
    }
    Ok(())
}

fn recover_one(ctx: &mut Ctx<'_>, write: &DocumentWrite) -> anyhow::Result<()> {
    let doc = &write.path;
    let Some(adapter) = adapter_for(ctx.adapters, doc) else {
        return ctx.ledger.drop_document_write(doc);
    };
    let now = lstat(&doc.under(&ctx.paths.root))?.map(|meta| Stat::of(&meta));
    let unchanged = match (write.prior, now) {
        (None, None) => true,
        (Some(prior), Some(stat)) => {
            prior.size == stat.size && prior.mtime_ns == stat.mtime_ns && prior.inode == stat.inode
        }
        _ => false,
    };
    if unchanged {
        return ctx.ledger.drop_document_write(doc);
    }
    let written = match adapter.read(&ctx.paths.root, doc) {
        Ok(cells) => cells.unwrap_or_default(),
        // Capture reports what it cannot read.
        Err(_) => return ctx.ledger.drop_document_write(doc),
    };
    finish(ctx, adapter, doc, &write.desired, &written)?;
    Ok(())
}
