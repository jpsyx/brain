//! The runner's inputs (plan unit M4.2): durable request rows and watcher
//! hints. `Restore` and `Dismiss` are served at once, between steps. And
//! (M5.8) the leases that ended since the last look.

use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use super::pass::Asks;
use super::serve::Loop;
use crate::client::{RequestArgs, RequestKind};
use crate::clock::{Clock, SystemClock};
use crate::conflicts::Seen;
use crate::engine::Engine;
use crate::ledger::RequestRow;
use crate::ledger::requests::DONE;
use crate::model::RelPath;
use crate::scheduler::ScheduleEvent;

impl Loop<'_> {
    /// Reads the request rows newer than the last one seen. Serves
    /// `Restore` and `Dismiss` at once, and returns the `Stop` rows meant
    /// for this runner. A `Stop` that names another runner's start time was
    /// meant for that one and is marked done.
    pub(super) fn read_requests(&mut self, engine: &mut Engine) -> anyhow::Result<Vec<i64>> {
        let mut stops = Vec::new();
        for row in self.board.open_requests(self.seen)? {
            self.seen = row.id;
            let wall = SystemClock.now_ms();
            let (kind, args) = match parse(&row) {
                Ok(parsed) => parsed,
                Err(error) => {
                    self.log(&format!(
                        "brain-sync request id={} kind={:?} unreadable: {error}",
                        row.id, row.kind
                    ));
                    self.board.finish_requests(&[row.id], wall, &error)?;
                    continue;
                }
            };
            self.log(&format!(
                "brain-sync request id={} kind={} paths={}",
                row.id,
                kind.as_str(),
                args.paths.len()
            ));
            match kind {
                RequestKind::Stop if args.runner.is_some_and(|ms| ms != self.started_ms) => {
                    self.board.finish_requests(&[row.id], wall, DONE)?;
                }
                RequestKind::Stop => stops.push(row.id),
                RequestKind::Restore | RequestKind::Dismiss => {
                    let outcome = choose(engine, kind, &args).map_or_else(
                        |error| format!("{error:#}"),
                        |()| DONE.to_owned(),
                    );
                    self.log(&format!(
                        "brain-sync request id={} kind={} outcome={outcome}",
                        row.id,
                        kind.as_str()
                    ));
                    self.board.finish_requests(&[row.id], wall, &outcome)?;
                    self.summary.invalidate();
                    // A pass publishes the revision it recorded.
                    self.feed(ScheduleEvent::Requested {
                        now: self.now(),
                        reconcile: false,
                    });
                }
                _ => {
                    let asks = Asks::of(kind, &args);
                    self.open.insert(row.id, asks);
                    self.buffered.extend(args.paths);
                    if asks.discover && self.pass.is_some() {
                        self.pending_discover = true;
                    }
                    self.feed(ScheduleEvent::Requested {
                        now: self.now(),
                        reconcile: asks.reconcile,
                    });
                }
            }
        }
        Ok(stops)
    }

    /// Every [`LEASE_CHECK`], or at once when `force` is set, ends the
    /// leases whose process is gone and the protection of unprotected
    /// paths. The engine hints each such path. True when one ended.
    pub(super) fn check_leases(
        &mut self,
        engine: &mut Engine,
        force: bool,
    ) -> anyhow::Result<bool> {
        let due = self
            .leases_checked
            .is_none_or(|at| at.elapsed() >= LEASE_CHECK);
        if !(force || due) {
            return Ok(false);
        }
        self.leases_checked = Some(Instant::now());
        Ok(!engine.check_leases()?.is_empty())
    }

    pub(super) fn read_hints(&mut self, hints: &Receiver<Vec<RelPath>>) {
        while let Ok(paths) = hints.try_recv() {
            if !paths.is_empty() {
                self.buffered.extend(paths);
                self.feed(ScheduleEvent::LocalChange { now: self.now() });
            }
        }
    }
}

/// How often the runner looks at every lease (plan unit M5.8).
const LEASE_CHECK: Duration = Duration::from_secs(5);

fn parse(row: &RequestRow) -> Result<(RequestKind, RequestArgs), String> {
    let kind = RequestKind::parse(&row.kind)
        .ok_or_else(|| format!("unknown sync request kind {:?}", row.kind))?;
    let args = serde_json::from_str(&row.args)
        .map_err(|error| format!("unreadable sync request arguments: {error}"))?;
    Ok((kind, args))
}

/// Serves a `Restore` or `Dismiss` request.
fn choose(engine: &mut Engine, kind: RequestKind, args: &RequestArgs) -> anyhow::Result<()> {
    let target = args
        .target
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("a {} request names no target", kind.as_str()))?;
    let seen = Seen {
        winner: args.winner,
        losers: args.losers.clone(),
        field_candidates: args.field_candidates.clone(),
    };
    if kind == RequestKind::Dismiss {
        return engine.dismiss_seen(target, &seen);
    }
    let revision = args
        .revision
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("a restore request names no revision"))?;
    engine.restore_seen(target, revision, &seen)
}
