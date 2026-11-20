//! Recovery of interrupted document writes (step 3 after a crash).

use super::write::{fingerprint, finish};
use crate::engine::Ctx;
use crate::ledger::{DocumentWrite, PendingKind};
use crate::table::{Cells, adapter_for};
use crate::testing::Crashed;

/// Finishes or drops each journaled document write (step 3 after a crash).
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

/// Finishes the write only when the file is provably the adapter's: its
/// fingerprint is the one journaled right after the write, or, when the
/// adapter never returned, it holds exactly the desired cells. Any other
/// file may hold a person's save, so the row is dropped: the entry is still
/// the one before the write, and the next capture or write diffs the file
/// against `disk` as it was, adopting the winners it holds and recording
/// anything else as an ordinary edit.
fn recover_one(ctx: &mut Ctx<'_>, write: &DocumentWrite) -> anyhow::Result<()> {
    let doc = &write.path;
    let Some(adapter) = adapter_for(ctx.adapters, doc) else {
        return ctx.ledger.drop_document_write(doc);
    };
    let now = fingerprint(&doc.under(&ctx.paths.root))?;
    let written = match &write.written {
        Some(written) if now == write.after => written.clone(),
        Some(_) => return ctx.ledger.drop_document_write(doc),
        None if now == write.prior => return ctx.ledger.drop_document_write(doc),
        None => match adapter.read(&ctx.paths.root, doc) {
            Ok(cells) if cells.as_ref().unwrap_or(&Cells::new()) == &write.desired => {
                write.desired.clone()
            }
            // Capture reports what it cannot read.
            _ => return ctx.ledger.drop_document_write(doc),
        },
    };
    finish(ctx, adapter, doc, &write.desired, &written)?;
    Ok(())
}
