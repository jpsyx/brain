//! Transfer slots (design D11, plan unit M2.5): control, small and large, for
//! uploads and for downloads, one job each. Control carries `format.json`,
//! heads and segments. Small carries blobs up to the large threshold, large
//! one bigger blob at a time, so a multi-gigabyte transfer never delays a
//! note.
//!
//! Every pump starts and polls its jobs here. Polls are paced: a running job
//! is polled at the next step, then at intervals doubling from 50 ms to 1 s,
//! since every poll of the daemon leaves a job entry behind. When the
//! remote's generation changes, every tracked job is forgotten and its pump
//! starts the work again. A failed blob job waits before its objects are
//! tried again: 1 s, then doubling to at most 60 s, per object, on the
//! engine's clock.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use anyhow::Context;

use crate::engine::TransferProgress;
use crate::remote::{JobId, JobState, Remote, RemoteError};

/// A small upload batch holds at most this many blobs...
pub(crate) const BATCH_BLOBS: usize = 500;
/// ...and at most this many bytes, unless its one blob is bigger.
pub(crate) const BATCH_BYTES: u64 = 16 * 1024 * 1024;

const FIRST_INTERVAL: Duration = Duration::from_millis(50);
const MAX_INTERVAL: Duration = Duration::from_secs(1);
const FIRST_RETRY_MS: i64 = 1_000;
const MAX_RETRY_MS: i64 = 60_000;

/// One of the six slots. Each runs one job at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Slot {
    ControlUp,
    SmallUp,
    LargeUp,
    ControlDown,
    SmallDown,
    LargeDown,
}

impl Slot {
    const fn upload(self) -> bool {
        matches!(self, Self::ControlUp | Self::SmallUp | Self::LargeUp)
    }
}

/// What a pump learns when it polls its job.
#[derive(Debug)]
pub(crate) enum Poll {
    Running,
    Done,
    /// The job failed, or its poll did. The slot is free again.
    Failed(anyhow::Error),
    /// The job is no longer tracked (the remote lost its jobs, or the engine
    /// shut down). Start the work again.
    Lost,
}

#[derive(Debug)]
struct Running {
    job: JobId,
    label: String,
    bytes: u64,
    total: Option<u64>,
    next_poll: Instant,
    interval: Duration,
}

#[derive(Clone, Copy, Debug)]
struct Retry {
    failures: u32,
    at_ms: i64,
}

/// The slots, their running jobs and the per-object retry times.
#[derive(Debug)]
pub(crate) struct Transfers {
    large_threshold: u64,
    running: BTreeMap<Slot, Running>,
    retries: BTreeMap<String, Retry>,
    /// Busy slots a pump is waiting for. A pump that would keep the slot
    /// busy (discover, fetch after fetch) yields it once its job ends.
    wanted: BTreeSet<Slot>,
    /// The remote's generation when the tracked jobs started.
    generation: Option<String>,
}

impl Transfers {
    pub fn new(large_threshold: u64) -> Self {
        Self {
            large_threshold,
            running: BTreeMap::new(),
            retries: BTreeMap::new(),
            wanted: BTreeSet::new(),
            generation: None,
        }
    }

    /// True for a blob that travels in the large slots.
    pub const fn is_large(&self, len: u64) -> bool {
        len > self.large_threshold
    }

    pub fn in_flight(&self) -> usize {
        self.running.len()
    }

    pub fn free(&self, slot: Slot) -> bool {
        !self.running.contains_key(&slot)
    }

    /// Asks for `slot`, busy now, to be left free for this pump next.
    pub fn want(&mut self, slot: Slot) {
        self.wanted.insert(slot);
    }

    /// True when another pump waits for `slot`.
    pub fn wanted(&self, slot: Slot) -> bool {
        self.wanted.contains(&slot)
    }

    /// One entry per running job, by slot.
    pub fn progress(&self) -> Vec<TransferProgress> {
        self.running
            .iter()
            .map(|(slot, running)| TransferProgress {
                upload: slot.upload(),
                label: running.label.clone(),
                bytes: running.bytes,
                total: running.total,
            })
            .collect()
    }

    /// Starts a job in `slot` when it is free. `None` when it is busy.
    pub fn start(
        &mut self,
        remote: &dyn Remote,
        slot: Slot,
        label: String,
        total: Option<u64>,
        start: impl FnOnce(&dyn Remote) -> Result<JobId, RemoteError>,
    ) -> anyhow::Result<Option<JobId>> {
        if !self.free(slot) {
            return Ok(None);
        }
        if self.generation.is_none() {
            self.generation = Some(
                remote
                    .generation()
                    .context("reading the remote's generation")?,
            );
        }
        let job = start(remote).with_context(|| format!("starting the transfer of {label}"))?;
        self.wanted.remove(&slot);
        self.running.insert(
            slot,
            Running {
                job,
                label,
                bytes: 0,
                total,
                next_poll: Instant::now(),
                interval: Duration::ZERO,
            },
        );
        Ok(Some(job))
    }

    /// Polls `job` when it is due. A finished or failed job leaves its slot.
    pub fn poll(&mut self, remote: &dyn Remote, job: JobId) -> Poll {
        let Some(slot) = self.slot_of(job) else {
            return Poll::Lost;
        };
        let Some(running) = self.running.get_mut(&slot) else {
            return Poll::Lost;
        };
        let now = Instant::now();
        if now < running.next_poll {
            return Poll::Running;
        }
        let state = remote.job(job);
        let label = running.label.clone();
        match state {
            Ok(JobState::Running { bytes, total }) => {
                running.bytes = bytes;
                running.total = total.or(running.total);
                running.interval = next_interval(running.interval);
                running.next_poll = now + running.interval;
                Poll::Running
            }
            Ok(JobState::Done) => {
                self.running.remove(&slot);
                Poll::Done
            }
            Ok(JobState::Failed(text)) => {
                self.running.remove(&slot);
                Poll::Failed(anyhow::anyhow!("the transfer of {label} failed: {text}"))
            }
            Err(error) => {
                self.running.remove(&slot);
                Poll::Failed(
                    anyhow::Error::new(error).context(format!("polling the transfer of {label}")),
                )
            }
        }
    }

    /// Forgets every tracked job when the remote's generation changed since
    /// they started. Asks the remote only when a poll is due.
    pub fn check_generation(&mut self, remote: &dyn Remote) -> anyhow::Result<()> {
        if self.running.is_empty() {
            self.generation = None;
            return Ok(());
        }
        let now = Instant::now();
        if self.running.values().all(|running| now < running.next_poll) {
            return Ok(());
        }
        let current = remote
            .generation()
            .context("reading the remote's generation")?;
        if self
            .generation
            .as_ref()
            .is_some_and(|known| *known != current)
        {
            self.running.clear();
            self.generation = None;
        } else {
            self.generation = Some(current);
        }
        Ok(())
    }

    /// Cancels every running job, best effort, and forgets them.
    pub fn shutdown(&mut self, remote: &dyn Remote) {
        for running in std::mem::take(&mut self.running).into_values() {
            let _ = remote.cancel(running.job);
        }
        self.generation = None;
    }

    /// False while `object` waits after a failed transfer.
    pub fn may_start(&self, object: &str, now_ms: i64) -> bool {
        self.retries
            .get(object)
            .is_none_or(|retry| now_ms >= retry.at_ms)
    }

    /// The transfer of these objects failed: each waits before it is tried
    /// again.
    pub fn failed<'a>(&mut self, objects: impl IntoIterator<Item = &'a str>, now_ms: i64) {
        for object in objects {
            let failures = self
                .retries
                .get(object)
                .map_or(1, |retry| retry.failures.saturating_add(1));
            let at_ms = now_ms.saturating_add(retry_delay_ms(failures));
            self.retries
                .insert(object.to_owned(), Retry { failures, at_ms });
        }
    }

    /// These objects moved: their next failure waits the shortest time again.
    pub fn succeeded<'a>(&mut self, objects: impl IntoIterator<Item = &'a str>) {
        for object in objects {
            self.retries.remove(object);
        }
    }

    fn slot_of(&self, job: JobId) -> Option<Slot> {
        self.running
            .iter()
            .find(|(_, running)| running.job == job)
            .map(|(slot, _)| *slot)
    }
}

/// How long to wait after a poll that found the job running.
fn next_interval(previous: Duration) -> Duration {
    if previous.is_zero() {
        FIRST_INTERVAL
    } else {
        (previous * 2).min(MAX_INTERVAL)
    }
}

/// How long an object waits after its `failures`-th failed transfer.
fn retry_delay_ms(failures: u32) -> i64 {
    let doublings = failures.saturating_sub(1).min(16);
    (FIRST_RETRY_MS << doublings).min(MAX_RETRY_MS)
}

/// How many of `sizes` (blob lengths, in order) the next small upload batch
/// takes: at most [`BATCH_BLOBS`] and [`BATCH_BYTES`], and always the first.
pub(crate) fn batch_len(sizes: &[u64]) -> usize {
    let mut bytes = 0_u64;
    let mut taken = 0;
    for &size in sizes.iter().take(BATCH_BLOBS) {
        bytes = bytes.saturating_add(size);
        if taken > 0 && bytes > BATCH_BYTES {
            break;
        }
        taken += 1;
    }
    taken
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::remote::PutMode;
    use crate::testing::MemoryRemote;

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn a_retry_waits_one_second_then_doubles_to_a_minute() {
        let delays: Vec<i64> = (1..=8).map(retry_delay_ms).collect();
        assert_eq!(
            delays,
            vec![1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000]
        );
        assert_eq!(retry_delay_ms(u32::MAX), 60_000);
    }

    #[test]
    fn a_batch_stops_at_500_blobs_or_16_mib() {
        assert_eq!(batch_len(&[1; 600]), 500);
        assert_eq!(batch_len(&[1, 1]), 2);
        assert_eq!(batch_len(&[10 * MIB, 6 * MIB, 1]), 2);
        assert_eq!(batch_len(&[10 * MIB, 7 * MIB]), 1);
        assert_eq!(batch_len(&[20 * MIB, 1]), 1, "always the first");
        assert_eq!(batch_len(&[]), 0);
    }

    #[test]
    fn an_object_waits_after_each_failure_until_it_moves() {
        let mut transfers = Transfers::new(1024);
        assert!(transfers.may_start("a", 0));
        transfers.failed(["a"], 0);
        assert!(!transfers.may_start("a", 999));
        assert!(transfers.may_start("a", 1_000));
        assert!(transfers.may_start("b", 0), "per object");
        transfers.failed(["a"], 1_000);
        assert!(!transfers.may_start("a", 2_999));
        assert!(transfers.may_start("a", 3_000));
        transfers.succeeded(["a"]);
        transfers.failed(["a"], 5_000);
        assert!(transfers.may_start("a", 6_000));
    }

    fn put(transfers: &mut Transfers, remote: &MemoryRemote, slot: Slot) -> Option<JobId> {
        let dir = tempfile::tempdir().expect("scratch");
        let src = dir.path().join("src");
        fs::write(&src, "bytes").expect("write");
        transfers
            .start(remote, slot, "heads/h.json".to_owned(), Some(5), |remote| {
                remote.start_put(&src, "heads/h.json", PutMode::Overwrite)
            })
            .expect("start")
    }

    #[test]
    fn a_slot_runs_one_job_and_reports_it() {
        let remote = MemoryRemote::new();
        remote.hold("heads/");
        let mut transfers = Transfers::new(1024);
        let job = put(&mut transfers, &remote, Slot::ControlUp).expect("a free slot");
        assert_eq!(put(&mut transfers, &remote, Slot::ControlUp), None);
        assert!(put(&mut transfers, &remote, Slot::SmallUp).is_some());
        assert!(matches!(transfers.poll(&remote, job), Poll::Running));
        assert_eq!(
            transfers.progress()[0],
            TransferProgress {
                upload: true,
                label: "heads/h.json".to_owned(),
                bytes: 0,
                total: Some(5),
            }
        );
        remote.release("heads/");
        transfers
            .running
            .get_mut(&Slot::ControlUp)
            .expect("running")
            .next_poll = Instant::now();
        assert!(matches!(transfers.poll(&remote, job), Poll::Done));
        assert!(transfers.free(Slot::ControlUp));
    }

    #[test]
    fn a_new_generation_or_a_shutdown_loses_the_jobs() {
        let remote = MemoryRemote::new();
        remote.hold("heads/");
        let mut transfers = Transfers::new(1024);
        let job = put(&mut transfers, &remote, Slot::ControlUp).expect("a free slot");
        transfers
            .check_generation(&remote)
            .expect("same generation");
        assert!(matches!(transfers.poll(&remote, job), Poll::Running));
        remote.bump_generation();
        transfers
            .running
            .get_mut(&Slot::ControlUp)
            .expect("running")
            .next_poll = Instant::now();
        transfers
            .check_generation(&remote)
            .expect("a new generation");
        assert!(matches!(transfers.poll(&remote, job), Poll::Lost));

        let job = put(&mut transfers, &remote, Slot::ControlUp).expect("a free slot");
        transfers.shutdown(&remote);
        assert!(matches!(transfers.poll(&remote, job), Poll::Lost));
        remote.release("heads/");
        assert!(
            matches!(remote.job(job), Ok(JobState::Failed(_))),
            "cancelled"
        );
        assert!(remote.keys().is_empty());
    }
}
