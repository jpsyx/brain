//! Placement (plan units M1.6, M2.3 and M2.5): every outbox revision that is
//! ready (its blobs are all remote) and not held (no earlier unplaced outbox
//! revision shares a target with it) gets the next sequence, in `ord` order,
//! filling segments of at most 5,000 mutations cut on revision boundaries.
//! Sequences therefore follow publish order, not capture order. Placing only
//! names the segments; each file is written from the ledger, one line at a
//! time, just before its upload, so a placement made before a restart is
//! rebuilt the same way.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use anyhow::{Context, ensure};

use super::segment::{self, MAX_MUTATIONS, Writer};
use crate::engine::Ctx;
use crate::ledger::{OwnSegment, Placement};
use crate::model::{Digest, Revision, RevisionId, Value};
use crate::testing::CrashPoint;

/// Places every ready revision of the outbox that is not held. Returns how
/// many outbox revisions wait behind a lost blob.
pub(super) fn place(ctx: &mut Ctx<'_>, lost: &BTreeSet<Digest>) -> anyhow::Result<usize> {
    if let Some(count) = &ctx.hooks.placements {
        count.fetch_add(1, Ordering::SeqCst);
    }
    let mut revs = Vec::new();
    let mut candidates = Vec::new();
    for row in ctx.ledger.outbox()? {
        let revision = known(ctx, row.rev)?;
        let (ready, lost) = readiness(ctx, &revision, lost)?;
        candidates.push(Candidate {
            ready,
            lost,
            targets: revision.mutations.iter().map(|m| m.target.key()).collect(),
        });
        revs.push(row.rev);
    }
    let (chosen, deferred) = select(&candidates);
    let stream = ctx.ledger.stream();
    let mut writer = Writer::new(io::sink(), stream, ctx.ledger.next_seq()?);
    let mut members = Vec::new();
    let mut placements = Vec::new();
    for index in chosen {
        let rev = revs[index];
        let revision = known(ctx, rev)?;
        if !writer.is_empty() && writer.mutations() + revision.mutations.len() > MAX_MUTATIONS {
            let next = Writer::new(io::sink(), stream, writer.next_seq());
            let (span, _) = std::mem::replace(&mut writer, next).finish()?;
            placements.push(Placement {
                segment: span.key,
                revisions: std::mem::take(&mut members),
            });
        }
        members.push((rev, writer.push(&revision)?));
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
        ctx.hooks.crash(CrashPoint::AfterPlace)?;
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

/// One outbox revision as placement sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Candidate {
    /// Every blob it needs is remote.
    pub ready: bool,
    /// A blob it needs is lost.
    pub lost: bool,
    /// Its targets' keys.
    pub targets: Vec<String>,
}

/// Which of `revisions` (in `ord` order) the placement takes, by index and
/// in order, and how many wait behind a lost blob: one with a lost blob, and
/// every later one sharing a target with a revision that waits for one.
pub(super) fn select(revisions: &[Candidate]) -> (Vec<usize>, usize) {
    // Targets of earlier revisions left unplaced, and of those that wait
    // behind a lost blob.
    let mut unplaced: BTreeSet<&str> = BTreeSet::new();
    let mut behind_lost: BTreeSet<&str> = BTreeSet::new();
    let mut chosen = Vec::new();
    let mut deferred = 0;
    for (index, revision) in revisions.iter().enumerate() {
        let targets = || revision.targets.iter().map(String::as_str);
        if revision.lost || targets().any(|target| behind_lost.contains(target)) {
            deferred += 1;
            behind_lost.extend(targets());
        }
        if revision.ready && !targets().any(|target| unplaced.contains(target)) {
            chosen.push(index);
        } else {
            unplaced.extend(targets());
        }
    }
    (chosen, deferred)
}

pub(super) fn known(ctx: &Ctx<'_>, rev: RevisionId) -> anyhow::Result<Revision> {
    ctx.ledger
        .revision(rev)?
        .with_context(|| format!("outbox revision {rev} is not in the ledger"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rev(ready: bool, targets: &[&str]) -> Candidate {
        Candidate {
            ready,
            lost: false,
            targets: targets.iter().map(|target| (*target).to_owned()).collect(),
        }
    }

    #[test]
    fn every_ready_revision_is_placed_in_ord_order() {
        let revisions = [rev(true, &["a"]), rev(true, &["b"]), rev(true, &["a", "c"])];
        assert_eq!(select(&revisions), (vec![0, 1, 2], 0));
    }

    #[test]
    fn an_unready_revision_holds_only_later_revisions_of_its_targets() {
        let revisions = [
            rev(false, &["big"]),
            rev(true, &["big"]),
            rev(true, &["small"]),
            rev(true, &["small", "big"]),
            rev(true, &["other"]),
        ];
        assert_eq!(select(&revisions), (vec![2, 4], 0));
    }

    #[test]
    fn a_held_revision_holds_later_revisions_of_its_other_targets() {
        let revisions = [
            rev(false, &["a"]),
            rev(true, &["a", "b"]),
            rev(true, &["b"]),
        ];
        assert_eq!(select(&revisions), (Vec::new(), 0));
    }

    #[test]
    fn revisions_behind_a_lost_blob_are_counted_as_deferred() {
        let mut lost = rev(false, &["a"]);
        lost.lost = true;
        let revisions = [
            lost,
            rev(true, &["a"]),
            rev(false, &["b"]),
            rev(true, &["b"]),
            rev(true, &["c"]),
        ];
        assert_eq!(select(&revisions), (vec![4], 2));
    }
}
