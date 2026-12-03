//! The object check: every current winner's blob looked up by its prefix's
//! listing, and a missing one this Mac holds uploaded again.

use std::collections::{BTreeMap, BTreeSet};

use super::{Repair, RepairReport, Wanted};
use crate::engine::Ctx;
use crate::layout;
use crate::ledger::Blob;
use crate::model::{Target, Value};
use crate::publish::available;
use crate::register::winner;
use crate::remote::PutMode;
use crate::staging;
use crate::transfer::{Poll, Slot};

impl Repair {
    /// One step of the object check: the running upload, the next upload,
    /// or the next prefix's listing.
    pub(super) fn objects(&mut self, ctx: &mut Ctx<'_>) -> anyhow::Result<Option<RepairReport>> {
        if let Some((job, wanted)) = self.upload.take() {
            match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => self.upload = Some((job, wanted)),
                Poll::Done => {
                    ctx.ledger.mark_remote(&[wanted.0])?;
                    staging::unstage(ctx.ledger, ctx.paths, wanted.0)?;
                    self.report.reuploaded.push(wanted.2);
                }
                Poll::Lost => self.uploads.push_front(wanted),
                Poll::Failed(error) => {
                    self.uploads.push_front(wanted);
                    return Err(error);
                }
            }
            return Ok(None);
        }
        if let Some(wanted) = self.uploads.pop_front() {
            self.start_upload(ctx, wanted)?;
            return Ok(None);
        }
        match self.prefixes.pop_first() {
            Some((prefix, wanted)) => {
                self.check_objects(ctx, &prefix, wanted)?;
                Ok(None)
            }
            None => Ok(Some(std::mem::take(&mut self.report))),
        }
    }

    /// Every current file winner with a blob value, grouped by the object
    /// prefix it is listed under.
    pub(super) fn wanted(
        &mut self,
        ctx: &Ctx<'_>,
    ) -> anyhow::Result<BTreeMap<String, Vec<Wanted>>> {
        let mut by_prefix: BTreeMap<String, Vec<Wanted>> = BTreeMap::new();
        for (target, candidates) in ctx.ledger.all_candidates()? {
            let Target::File(path) = target else {
                continue;
            };
            let Some(Value::Blob { sha256, len }) = winner(&candidates).map(|c| c.value.clone())
            else {
                continue;
            };
            self.report.objects += 1;
            let key = layout::object(&sha256);
            let prefix = key.rsplit_once('/').map_or(key.as_str(), |(dir, _)| dir);
            by_prefix.entry(prefix.to_owned()).or_default().push((
                sha256,
                len,
                path.as_str().to_owned(),
            ));
        }
        Ok(by_prefix)
    }

    /// Lists one prefix. A missing object is marked not remote, then queued
    /// for upload when this Mac has its bytes and reported otherwise.
    fn check_objects(
        &mut self,
        ctx: &mut Ctx<'_>,
        prefix: &str,
        wanted: Vec<Wanted>,
    ) -> anyhow::Result<()> {
        let present: BTreeSet<String> = ctx
            .remote
            .list(prefix)?
            .into_iter()
            .map(|entry| entry.key)
            .collect();
        let mut queued = BTreeSet::new();
        for item in wanted {
            if present.contains(&layout::object(&item.0)) {
                continue;
            }
            if let Some(blob) = ctx.ledger.blob(item.0)? {
                ctx.ledger.put_blob(
                    item.0,
                    &Blob {
                        remote: false,
                        ..blob
                    },
                )?;
            }
            if queued.contains(&item.0) {
                continue;
            }
            if available(ctx, item.0)? {
                queued.insert(item.0);
                self.uploads.push_back(item);
            } else {
                self.report.missing.push(item.2);
            }
        }
        Ok(())
    }

    /// Starts the upload of `wanted` when its slot is free, or queues it
    /// again.
    fn start_upload(&mut self, ctx: &mut Ctx<'_>, wanted: Wanted) -> anyhow::Result<()> {
        let slot = if ctx.transfers.is_large(wanted.1) {
            Slot::LargeUp
        } else {
            Slot::SmallUp
        };
        let source = ctx.paths.staged(&wanted.0);
        let key = layout::object(&wanted.0);
        let started = ctx.transfers.start(
            ctx.remote,
            slot,
            wanted.2.clone(),
            Some(wanted.1),
            |remote| remote.start_put(&source, &key, PutMode::Immutable),
        )?;
        match started {
            Some(job) => self.upload = Some((job, wanted)),
            None => self.uploads.push_front(wanted),
        }
        Ok(())
    }
}
