//! Installing winners by guarded exchange (plan unit M2.4, design 4.5). The
//! pump has revalidated each path (step 2). This module prepares the install
//! files (3), journals them (4), swaps them in (5), and settles them (6 and
//! 7, see `settle`). A deletion moves the file aside the same way. A
//! displaced file is unlinked only after the ledger commits.
//!
//! A pump installs its plans as one group (M2 review), so the drive is
//! flushed twice per group instead of three times per file: once after
//! every install file and new directory was sent to it, before any journal
//! row or swap, and once after every swapped directory was, before any
//! commit. Each install sees the same order of durable writes as when it
//! flushed alone.

use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, SystemTime};

use anyhow::{Context, anyhow};

use super::exchange::{Moved, flush_drive, fsync_file, open_dir, open_parent, swap};
use super::settle::{self, Checked, abandon};
use crate::capture::{Stat, lstat};
use crate::engine::Ctx;
use crate::ledger::{Apply, ApplyState, Entry, PendingKind};
use crate::model::{RelPath, Value};
use crate::resolve::Plan;
use crate::testing::{CrashPoint, Crashed};

/// What installing one plan came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The winner is on disk and in the ledger.
    Applied,
    /// The path changed under the install: capture it first.
    Hint,
    /// The install cannot happen now. A `pending` row says why.
    Deferred,
}

/// True when a live lease protects the path (design 4.9, plan unit M5.8).
/// A process lease whose process is gone is removed here.
pub(super) fn protected(ctx: &mut Ctx<'_>, path: &RelPath, now: i64) -> anyhow::Result<bool> {
    ctx.leases.live(ctx.ledger, path, now)
}

/// One revalidated plan to install. `present` when a regular file matching
/// the path's entry is there.
pub(super) struct Install {
    pub plan: Plan,
    pub present: bool,
}

/// One install past step 3: its journal row and what it writes.
struct Prepared {
    index: usize,
    apply: Apply,
    entry: Option<Entry>,
    present: bool,
}

/// Installs a group of plans and returns each one's outcome, in order. A
/// plan that fails gets its error; only a test crash stops the group.
pub(super) fn install(
    ctx: &mut Ctx<'_>,
    group: &[Install],
) -> anyhow::Result<Vec<anyhow::Result<Outcome>>> {
    let mut out: Vec<anyhow::Result<Outcome>> = group.iter().map(|_| Ok(Outcome::Hint)).collect();
    let mut prepared = Vec::new();
    for (index, one) in group.iter().enumerate() {
        match step3(ctx, index, one) {
            Ok(Step3::Ready(ready)) => prepared.push(*ready),
            Ok(Step3::Absent) => out[index] = finish_absent(ctx, one),
            Ok(Step3::Hint) => out[index] = Ok(Outcome::Hint),
            Err(error) => out[index] = Err(error),
        }
    }
    if prepared.is_empty() {
        return Ok(out);
    }
    flush_drive(&open_dir(&ctx.paths.install)?)?;

    // Step 4: the journal rows, committed before anything moves.
    let mut journaled = Vec::new();
    let rows: Vec<&Apply> = prepared.iter().map(|ready| &ready.apply).collect();
    let results = match ctx.ledger.begin_applies(&rows) {
        Ok(results) => results,
        Err(error) => prepared
            .iter()
            .map(|_| Err(anyhow!("{error:#}")))
            .collect(),
    };
    for (ready, result) in prepared.into_iter().zip(results) {
        match result {
            Ok(()) => journaled.push(ready),
            Err(error) => {
                if ready.apply.state == ApplyState::Prepared {
                    let _ = fs::remove_file(&ready.apply.install);
                }
                out[ready.index] = Err(error);
            }
        }
    }
    if !journaled.is_empty() {
        ctx.hooks.crash(CrashPoint::AfterApplyJournal)?;
    }

    // Step 5: the swaps.
    let mut swapped = Vec::new();
    for ready in journaled {
        let moved = step5(ctx, &ready);
        match moved {
            Ok(Moved::Done) => swapped.push(ready),
            moved => out[ready.index] = not_swapped(ctx, &ready.apply, moved),
        }
    }
    if swapped.is_empty() {
        return Ok(out);
    }
    ctx.hooks.crash(CrashPoint::AfterSwap)?;

    // Steps 6 and 7.
    let values: Vec<Value> = swapped
        .iter()
        .map(|ready| group[ready.index].plan.winner.value.clone())
        .collect();
    let mut checked: Vec<(usize, Checked<'_>)> = Vec::new();
    for (ready, value) in swapped.iter().zip(&values) {
        match settle::check(ctx, &ready.apply, value, ready.entry.as_ref()) {
            Ok(Some(one)) => checked.push((ready.index, one)),
            Ok(None) => out[ready.index] = Ok(Outcome::Hint),
            Err(error) => out[ready.index] = Err(error),
        }
    }
    let applies: Vec<&Apply> = checked.iter().map(|(_, one)| one.apply).collect();
    if let Err(error) = settle::flush(ctx, &applies) {
        for (index, _) in &checked {
            out[*index] = Err(anyhow!("{error:#}"));
        }
        return Ok(out);
    }
    for (index, one) in &checked {
        out[*index] = match settle::commit(ctx, one) {
            Err(error) if error.is::<Crashed>() => return Err(error),
            result => result,
        };
    }
    Ok(out)
}

/// What step 3 found for one plan.
enum Step3 {
    Ready(Box<Prepared>),
    /// A deletion of an absent file: nothing moves.
    Absent,
    /// The file to delete vanished since revalidation: capture it first.
    Hint,
}

/// Step 3. A blob: the install file is cloned from the staged blob, given
/// its modification time and sent to the drive, and missing parent
/// directories are created. A deletion of a present file: its inode.
fn step3(ctx: &Ctx<'_>, index: usize, one: &Install) -> anyhow::Result<Step3> {
    let plan = &one.plan;
    let started = ctx.clock.now_ms();
    match &plan.winner.value {
        Value::Blob { sha256, .. } => {
            let install = ctx.paths.install.join(fresh_name());
            let mtime_ms = plan.mtime_ms.unwrap_or(plan.winner.at);
            let entry = match prepare(&ctx.paths.staged(sha256), &install, mtime_ms) {
                Ok(stat) => stat.entry(*sha256),
                Err(error) => {
                    let _ = fs::remove_file(&install);
                    return Err(error.context(format!("preparing the install of {}", plan.path)));
                }
            };
            if !one.present {
                open_parent(&ctx.paths.root, &plan.path, true)?;
            }
            let prior = if one.present {
                ctx.ledger.entry(&plan.path)?
            } else {
                None
            };
            Ok(Step3::Ready(Box::new(Prepared {
                index,
                apply: Apply {
                    path: plan.path.clone(),
                    rev: plan.winner.rev,
                    install,
                    inode: entry.inode,
                    state: ApplyState::Prepared,
                    started,
                    prior,
                },
                entry: Some(entry),
                present: one.present,
            })))
        }
        Value::Deleted if one.present => {
            let full = plan.path.under(&ctx.paths.root);
            let Some(meta) = lstat(&full)? else {
                return Ok(Step3::Hint);
            };
            Ok(Step3::Ready(Box::new(Prepared {
                index,
                apply: Apply {
                    path: plan.path.clone(),
                    rev: plan.winner.rev,
                    install: ctx.paths.displaced.join(fresh_name()),
                    inode: Stat::of(&meta).inode,
                    state: ApplyState::Removing,
                    started,
                    prior: ctx.ledger.entry(&plan.path)?,
                },
                entry: None,
                present: true,
            })))
        }
        Value::Deleted => Ok(Step3::Absent),
        other => Err(anyhow!("a file cannot hold {other:?}")),
    }
}

/// A deletion whose file is already absent: only the ledger changes.
fn finish_absent(ctx: &mut Ctx<'_>, one: &Install) -> anyhow::Result<Outcome> {
    ctx.ledger
        .finish_apply(&one.plan.path, &Value::Deleted, None, None)?;
    Ok(Outcome::Applied)
}

/// Step 5: `EXCHANGE` over a present file, `NOREPLACE` where none is, and
/// for a deletion `NOREPLACE` from the path into `displaced/`.
fn step5(ctx: &mut Ctx<'_>, ready: &Prepared) -> anyhow::Result<Moved> {
    let apply = &ready.apply;
    if let Some(hook) = ctx.hooks.after_revalidate.as_mut() {
        hook(&apply.path.under(&ctx.paths.root));
    }
    let unsupported = ctx.hooks.swap_unsupported;
    let removing = apply.state == ApplyState::Removing;
    let create = !removing && !ready.present;
    let Some((parent, leaf)) = open_parent(&ctx.paths.root, &apply.path, create)? else {
        return Ok(Moved::Missing);
    };
    if unsupported {
        return Ok(Moved::Unsupported);
    }
    let name = apply
        .install
        .file_name()
        .and_then(|name| name.to_str())
        .context("an install file name")?;
    if removing {
        swap(
            &parent,
            &leaf,
            &open_dir(&ctx.paths.displaced)?,
            name,
            false,
        )
    } else {
        swap(
            &open_dir(&ctx.paths.install)?,
            name,
            &parent,
            &leaf,
            ready.present,
        )
    }
}

/// An install whose swap did not happen: its install file and journal row
/// are removed and the target is left as it was.
fn not_swapped(
    ctx: &mut Ctx<'_>,
    apply: &Apply,
    moved: anyhow::Result<Moved>,
) -> anyhow::Result<Outcome> {
    let outcome = match moved {
        Ok(Moved::Done) => unreachable!("a swap that happened is settled"),
        Ok(Moved::Exists | Moved::Missing) => Ok(Outcome::Hint),
        Ok(Moved::Unsupported) => {
            let now = ctx.clock.now_ms();
            ctx.ledger.set_pending(
                apply.path.as_str(),
                PendingKind::NoExchange,
                "this filesystem cannot swap files atomically, so the file was not replaced",
                now,
            )?;
            Ok(Outcome::Deferred)
        }
        Err(error) => Err(error.context(format!("installing {}", apply.path))),
    };
    abandon(ctx, apply)?;
    outcome
}

/// Step 3 for a blob: clones the staged blob to `install`, sets its
/// modification time, sends it to the drive, and returns its stat.
fn prepare(staged: &Path, install: &Path, mtime_ms: i64) -> anyhow::Result<Stat> {
    fs::copy(staged, install)?;
    let ms = u64::try_from(mtime_ms).unwrap_or(0);
    // Read-only is enough to set the time of a file this process owns, and
    // the clone keeps the staged blob's mode, which may be read-only.
    let file = File::open(install)?;
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(ms))?;
    fsync_file(&file)?;
    let meta = lstat(install)?.context("the install file vanished")?;
    Ok(Stat::of(&meta))
}

fn fresh_name() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
