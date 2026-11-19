//! The materialize pump (design 4.5, plan unit M1.6): fetch and verify the
//! winner's blob, revalidate the path against the index, install, and record
//! it in one transaction.
//!
//! This is M1's version: install is a plain rename. M2 replaces it with the
//! guarded exchange.

mod install;

use std::collections::BTreeMap;
use std::fs;

use anyhow::bail;

use crate::capture::{Stat, hash_file, lstat, place};
use crate::config::Paths;
use crate::engine::Ctx;
use crate::job::finished;
use crate::layout;
use crate::ledger::Blob;
use crate::model::{Digest, RelPath, Value};
use crate::publish::remove_if_present;
use crate::remote::JobId;
use crate::resolve::Plan;

/// The materialize pump's downloads, one per blob.
#[derive(Default)]
pub(crate) struct Materializer {
    downloads: BTreeMap<Digest, JobId>,
}

/// What one pump call did.
#[derive(Default)]
pub(crate) struct Applied {
    /// Paths installed or removed.
    pub applied: Vec<RelPath>,
    /// Paths that changed since capture last saw them: capture them first.
    pub hints: Vec<RelPath>,
}

impl Materializer {
    pub fn in_flight(&self) -> usize {
        self.downloads.len()
    }

    /// Harvests finished downloads, and when `install` is set installs every
    /// plan whose blob is staged and whose path still matches the index.
    pub fn pump(
        &mut self,
        ctx: &mut Ctx<'_>,
        plans: &[Plan],
        install: bool,
    ) -> anyhow::Result<Applied> {
        self.harvest(ctx)?;
        let mut done = Applied::default();
        if !install {
            return Ok(done);
        }
        for plan in plans {
            if !unchanged(ctx, &plan.path)? {
                done.hints.push(plan.path.clone());
                continue;
            }
            if let Value::Blob { sha256, .. } = &plan.winner.value {
                if !staged(ctx, sha256)? {
                    if !self.downloads.contains_key(sha256) {
                        let part = part_file(ctx.paths, sha256);
                        let job = ctx.remote.start_get(&layout::object(sha256), &part)?;
                        self.downloads.insert(*sha256, job);
                    }
                    continue;
                }
            }
            install::install(ctx, plan)?;
            done.applied.push(plan.path.clone());
        }
        Ok(done)
    }

    /// Verifies and stages every finished download. A digest mismatch deletes
    /// the file and is an error once the other downloads are harvested.
    fn harvest(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<()> {
        let mut first_error = None;
        for (digest, job) in std::mem::take(&mut self.downloads) {
            match finished(ctx.remote, job, "the blob download") {
                Ok(false) => {
                    self.downloads.insert(digest, job);
                }
                Ok(true) => {
                    if let Err(error) = stage_download(ctx, &digest) {
                        first_error.get_or_insert(error);
                    }
                }
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

fn part_file(paths: &Paths, digest: &Digest) -> std::path::PathBuf {
    paths.scratch.join(format!("{digest}.part"))
}

fn stage_download(ctx: &mut Ctx<'_>, digest: &Digest) -> anyhow::Result<()> {
    let part = part_file(ctx.paths, digest);
    let (actual, len) = hash_file(&part)?;
    if actual != *digest {
        remove_if_present(&part)?;
        bail!("the download of blob {digest} has digest {actual}");
    }
    place(ctx.paths, &part, digest)?;
    ctx.ledger.put_blob(
        *digest,
        &Blob {
            len,
            staged: true,
            remote: true,
        },
    )
}

/// True when a staged copy of the blob exists.
fn staged(ctx: &Ctx<'_>, digest: &Digest) -> anyhow::Result<bool> {
    Ok(ctx.ledger.blob(*digest)?.is_some_and(|blob| blob.staged)
        && fs::metadata(ctx.paths.staged(digest)).is_ok_and(|meta| meta.is_file()))
}

/// True when the path is as capture last saw it: absent with no entry, or a
/// regular file whose stat fields match its entry.
fn unchanged(ctx: &Ctx<'_>, path: &RelPath) -> anyhow::Result<bool> {
    let entry = ctx.ledger.entry(path)?;
    Ok(match (lstat(&path.under(&ctx.paths.root))?, entry) {
        (None, None) => true,
        (Some(meta), Some(entry)) => meta.is_file() && Stat::of(&meta).matches(&entry),
        _ => false,
    })
}
