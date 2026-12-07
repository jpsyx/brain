//! This stream's head, fetched and compared with its newest durable segment.

use std::fs;

use anyhow::Context as _;

use super::Stage;
use crate::engine::Ctx;
use crate::layout;
use crate::publish::{head::Head, remove_if_present};
use crate::transfer::Slot;

/// The file this stream's head is fetched to for the comparison.
const HEAD_FILE: &str = "repair-head.json";

/// The last sequence of this stream's newest durable segment.
pub(super) fn last_durable(ctx: &Ctx<'_>) -> anyhow::Result<u64> {
    Ok(ctx
        .ledger
        .own_segments(1)?
        .last()
        .map_or(0, |segment| segment.last))
}

/// Starts fetching this stream's head, or asks for a rewrite when it is
/// missing and this stream has durable segments.
pub(super) fn own_head(ctx: &mut Ctx<'_>) -> anyhow::Result<Stage> {
    let key = layout::head(&ctx.ledger.stream());
    if ctx.remote.stat(&key)?.is_none() {
        return Ok(if last_durable(ctx)? > 0 {
            Stage::Rewrite
        } else {
            Stage::Listing
        });
    }
    let file = ctx.paths.incoming.join(HEAD_FILE);
    let job = ctx
        .transfers
        .start(ctx.remote, Slot::ControlDown, key.clone(), None, |remote| {
            remote.start_get(&key, &file)
        })?;
    Ok(job.map_or(Stage::OwnHead, Stage::Fetching))
}

/// The fetched head: rewritten when it names an older last sequence than
/// this stream's newest durable segment.
pub(super) fn fetched(ctx: &Ctx<'_>) -> anyhow::Result<Stage> {
    let file = ctx.paths.incoming.join(HEAD_FILE);
    let bytes = fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
    remove_if_present(&file)?;
    let last = last_durable(ctx)?;
    let behind = match Head::parse(&bytes) {
        Ok(head) => head.last_seq < last,
        Err(error) => {
            ctx.log(&format!(
                "brain-sync repair: this stream's fetched head does not parse ({error:#}); rewriting it"
            ));
            true
        }
    };
    Ok(if behind {
        Stage::Rewrite
    } else {
        Stage::Listing
    })
}
