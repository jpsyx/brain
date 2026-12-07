//! Recovery of interrupted document writes (step 3 after a crash).

use super::write::{fingerprint, finish};
use crate::engine::Ctx;
use crate::ledger::{DocumentWrite, PendingKind};
use crate::table::{Cells, adapter_for, filled, fills};
use crate::testing::Crashed;

/// Finishes or drops each journaled document write (step 3 after a crash).
pub(in crate::materialize) fn recover(ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
    for write in ctx.ledger.document_writes()? {
        if let Err(error) = recover_one(ctx, &write) {
            if error.is::<Crashed>() {
                return Err(error);
            }
            ctx.log(&format!(
                "brain-sync materialize: recovering the interrupted write of {} failed: {error:#}",
                write.path.as_str()
            ));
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
/// adapter never returned, it holds exactly the desired cells apart from the
/// adapter's fills. Any other file may hold a person's save, so the row is
/// dropped: the entry is still the one before the write, and the next
/// capture or write diffs the file against `disk` as it was, adopting the
/// winners it holds and recording anything else as an ordinary edit. The
/// fills the adapter wrote are recorded on disk first, so that diff never
/// publishes one (M3 review).
fn recover_one(ctx: &mut Ctx<'_>, write: &DocumentWrite) -> anyhow::Result<()> {
    let doc = &write.path;
    let Some(adapter) = adapter_for(ctx.adapters, doc) else {
        return ctx.ledger.drop_document_write(doc);
    };
    let now = fingerprint(&doc.under(&ctx.paths.root))?;
    let written = match &write.written {
        Some(written) if now == write.after => written.clone(),
        Some(written) => return drop_keeping_fills(ctx, write, written),
        None if now == write.prior => return ctx.ledger.drop_document_write(doc),
        None => match adapter.read(&ctx.paths.root, doc) {
            Ok(cells) => {
                let file = cells.unwrap_or_default();
                let mut unfilled = file.clone();
                unfilled.retain(|target, _| !filled(target, &write.desired, &file));
                if unfilled != write.desired {
                    return drop_keeping_fills(ctx, write, &file);
                }
                file
            }
            // Capture reports what it cannot read.
            Err(error) => {
                ctx.log(&format!(
                    "brain-sync materialize: reading {} while recovering its interrupted write failed: {error:#}; dropping the journal row",
                    doc.as_str()
                ));
                return ctx.ledger.drop_document_write(doc);
            }
        },
    };
    finish(ctx, adapter, doc, &write.desired, &written)?;
    Ok(())
}

/// Drops the journal row of `write`, recording the fills `written` holds.
fn drop_keeping_fills(
    ctx: &mut Ctx<'_>,
    write: &DocumentWrite,
    written: &Cells,
) -> anyhow::Result<()> {
    ctx.ledger.keep_fills(&fills(&write.desired, written))?;
    ctx.ledger.drop_document_write(&write.path)
}
