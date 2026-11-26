//! Capture of one ordinary file (plan units M1.6 and M2.1): compare it with
//! the index and the registers (contract 5.3), and stage its content when it
//! changed.

use std::collections::BTreeMap;
use std::fs::Metadata;

use super::path::Observed;
use super::stage::{Staged, Stat, stage_with};
use super::{Examined, Found, set_entry, tombstone};
use crate::engine::Ctx;
use crate::join::newer;
use crate::ledger::{Blob, JoinNote, PendingKind};
use crate::model::{Digest, Mutation, RelPath, Target, Value};
use crate::register::{clamp_at, winner};
use crate::staging;
use crate::testing::CrashPoint;

/// Compares one path with the index and the registers (contract 5.3): no
/// change, an adoption, a new mutation observing the shown set, or a
/// problem.
pub(super) fn examine(
    ctx: &mut Ctx<'_>,
    path: &RelPath,
    seen: Observed,
    now: i64,
    hashed: &mut usize,
) -> anyhow::Result<Examined> {
    let known = ctx.ledger.entry(path)?;
    let mut fresh_copy = None;
    let (value, entry, mtime_ms) = match seen {
        Observed::File(meta) => {
            if ctx.policy.too_large(meta.len()) {
                return Ok(Examined::Skipped);
            }
            let stat = Stat::of(&meta);
            if known.is_some_and(|entry| stat.matches(&entry)) {
                return Ok(Examined::Clean);
            }
            *hashed += 1;
            let (sha256, len, fresh) = match read(ctx, path, &meta)? {
                Ok(staged) => staged,
                Err((kind, detail)) => {
                    return Ok(Examined::Problem {
                        path: path.to_string(),
                        kind,
                        detail,
                    });
                }
            };
            let entry = stat.entry(sha256);
            // A copy this read staged is dropped unless it is recorded. The
            // same digest as the entry is not enough to call the file clean:
            // a crash after a local revision leaves the entry behind `disk`,
            // so the value is compared with `disk` below.
            fresh_copy = fresh.then_some(sha256);
            (
                Value::Blob { sha256, len },
                Some(entry),
                Some(stat.mtime_ms()),
            )
        }
        // A directory, or a file where a parent directory should be, means
        // the file is gone.
        Observed::Absent | Observed::Dir | Observed::Blocked { .. } => {
            if tombstone::exempt(ctx, path)? {
                return Ok(Examined::Skipped);
            }
            (Value::Deleted, None, None)
        }
        Observed::Unsupported { at, detail } => {
            return Ok(Examined::Problem {
                path: at.to_string(),
                kind: PendingKind::Unsupported,
                detail,
            });
        }
        Observed::Unreadable(detail) => {
            return Ok(Examined::Problem {
                path: path.to_string(),
                kind: PendingKind::Unreadable,
                detail,
            });
        }
    };

    let target = Target::File(path.clone());
    let disk = ctx.ledger.disk(&target)?;
    // A file this ledger never knew on disk is seen for the first time: a
    // join notes what it found there (M6.3).
    let first = disk.is_none();
    if disk.unwrap_or(Value::Deleted) == value {
        set_entry(ctx, path, entry.as_ref())?;
        return discard(ctx, fresh_copy);
    }
    let candidates = ctx.ledger.candidates(&target)?;
    let best = winner(&candidates);
    if best.is_some_and(|winner| winner.value == value) {
        if first {
            ctx.join.note(ctx.ledger, path, JoinNote::Adopted, &[])?;
        }
        ctx.ledger.adopt_file(path, &value, entry.as_ref())?;
        return discard(ctx, fresh_copy);
    }
    let at = clamp_at(
        mtime_ms.unwrap_or(now),
        ctx.ledger.newest_shown_at(&target)?,
        now,
    );
    if first {
        let note = best.map_or(JoinNote::Published, |best| {
            JoinNote::Differing(newer(at, ctx.ledger.replica(), best))
        });
        ctx.join.note(ctx.ledger, path, note, &[])?;
    }
    Ok(Examined::Change(Box::new(Found {
        mutation: Mutation {
            observed: ctx.ledger.shown(&target)?,
            target,
            value,
            at,
            mtime_ms,
            ext: BTreeMap::new(),
        },
        path: path.clone(),
        entry,
        document: false,
    })))
}

/// A staged file's digest and length, and whether the copy is fresh.
type Read = (Digest, u64, bool);

/// A path found clean: the copy its read staged, if it was the first, is
/// not kept, since no revision refers to it.
fn discard(ctx: &mut Ctx<'_>, fresh_copy: Option<Digest>) -> anyhow::Result<Examined> {
    if let Some(digest) = fresh_copy {
        staging::unstage(ctx.ledger, ctx.paths, digest)?;
    }
    Ok(Examined::Clean)
}

/// Stages the file at `path` and records its blob, or says what stopped it.
/// Also says whether the copy is fresh: no staged copy was recorded before.
fn read(
    ctx: &mut Ctx<'_>,
    path: &RelPath,
    meta: &Metadata,
) -> anyhow::Result<Result<Read, (PendingKind, String)>> {
    let full = path.under(&ctx.paths.root);
    let genesis = ctx.genesis.active();
    let after_clone = ctx.hooks.after_clone.as_deref_mut();
    let (staged, sha1) = stage_with(ctx.paths, &full, meta, after_clone, genesis)?;
    let (sha256, len) = match staged {
        Staged::Done(sha256, len) => (sha256, len),
        Staged::Vanished | Staged::Changing => {
            return Ok(Err((
                PendingKind::Changing,
                "the file changed while it was read".to_owned(),
            )));
        }
        Staged::Unreadable(detail) => return Ok(Err((PendingKind::Unreadable, detail))),
    };
    ctx.hooks.crash(CrashPoint::AfterStage)?;
    let before = ctx.ledger.blob(sha256)?;
    ctx.ledger.put_blob(
        sha256,
        &Blob {
            len,
            staged: true,
            remote: before.is_some_and(|blob| blob.remote),
        },
    )?;
    if let Some(sha1) = sha1 {
        ctx.ledger.set_blob_sha1(sha256, &sha1)?;
    }
    Ok(Ok((sha256, len, !before.is_some_and(|blob| blob.staged))))
}
