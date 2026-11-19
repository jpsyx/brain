//! Placement (plan units M1.6 and M2.3): the leading outbox revisions whose
//! blobs are all remote get the next sequences, filling segments of at most
//! 5,000 mutations cut on revision boundaries. Placing only names the
//! segments; each file is written from the ledger, one line at a time, just
//! before its upload, so a placement made before a restart is rebuilt the
//! same way.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::PathBuf;

use anyhow::{Context, ensure};

use super::segment::{self, MAX_MUTATIONS, Writer};
use crate::engine::Ctx;
use crate::ledger::{OwnSegment, Placement};
use crate::model::{Digest, Revision, RevisionId, Value};

/// Places the leading ready revisions of the outbox. Returns how many
/// outbox revisions wait behind a lost blob.
pub(super) fn place(ctx: &mut Ctx<'_>, lost: &BTreeSet<Digest>) -> anyhow::Result<usize> {
    let rows = ctx.ledger.outbox()?;
    let stream = ctx.ledger.stream();
    let mut writer = Writer::new(io::sink(), stream, ctx.ledger.next_seq()?);
    let mut members = Vec::new();
    let mut placements = Vec::new();
    let mut deferred = 0;
    for (index, row) in rows.iter().enumerate() {
        let revision = known(ctx, row.rev)?;
        let (remote, waits) = readiness(ctx, &revision, lost)?;
        if !remote {
            if waits {
                deferred = rows.len() - index;
            }
            break;
        }
        if !writer.is_empty() && writer.mutations() + revision.mutations.len() > MAX_MUTATIONS {
            let next = Writer::new(io::sink(), stream, writer.next_seq());
            let (span, _) = std::mem::replace(&mut writer, next).finish()?;
            placements.push(Placement {
                segment: span.key,
                revisions: std::mem::take(&mut members),
            });
        }
        members.push((row.rev, writer.push(&revision)?));
    }
    if !writer.is_empty() {
        let (span, _) = writer.finish()?;
        placements.push(Placement {
            segment: span.key,
            revisions: members,
        });
    }
    if !placements.is_empty() {
        ctx.ledger.place(&placements)?;
    }
    Ok(deferred)
}

/// Whether every blob of `revision` is remote, and whether one is lost.
fn readiness(
    ctx: &Ctx<'_>,
    revision: &Revision,
    lost: &BTreeSet<Digest>,
) -> anyhow::Result<(bool, bool)> {
    let mut remote = true;
    let mut waits = false;
    for mutation in &revision.mutations {
        if let Value::Blob { sha256, .. } = mutation.value {
            remote &= ctx.ledger.blob(sha256)?.is_some_and(|blob| blob.remote);
            waits |= lost.contains(&sha256);
        }
    }
    Ok((remote, waits))
}

/// Writes a placed segment's file in `outgoing/` from its outbox rows (same
/// sequences, same bytes, same name) and returns its path.
pub(super) fn write(ctx: &Ctx<'_>, segment: &OwnSegment) -> anyhow::Result<PathBuf> {
    let name = segment::file_name(&segment.name);
    let file = ctx.paths.outgoing.join(name);
    let part = ctx.paths.outgoing.join(format!("{name}.part"));
    let out = File::create(&part).with_context(|| format!("writing {}", part.display()))?;
    let mut writer = Writer::new(BufWriter::new(out), ctx.ledger.stream(), segment.first);
    for (seq, rev) in ctx.ledger.placed_in(&segment.name)? {
        ensure!(
            seq == writer.next_seq(),
            "segment {} has no revision at sequence {}",
            segment.name,
            writer.next_seq()
        );
        writer.push(&known(ctx, rev)?)?;
    }
    let (span, out) = writer.finish()?;
    out.into_inner()
        .map_err(io::IntoInnerError::into_error)
        .with_context(|| format!("writing {}", part.display()))?;
    ensure!(
        span.key == segment.name,
        "rebuilding {} gave {} instead",
        segment.name,
        span.key
    );
    fs::rename(&part, &file).with_context(|| format!("writing {}", file.display()))?;
    Ok(file)
}

pub(super) fn known(ctx: &Ctx<'_>, rev: RevisionId) -> anyhow::Result<Revision> {
    ctx.ledger
        .revision(rev)?
        .with_context(|| format!("outbox revision {rev} is not in the ledger"))
}
