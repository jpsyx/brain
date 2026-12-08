//! Transfer slots (design D11, plan unit M2.5): control, small and large, for
//! uploads and for downloads, one job each, and one listing slot that a
//! genesis's legacy listing, catch-ups and repair share in first-come turns
//! (M6.2, M7.5, M7.6 B11). Control carries `format.json`,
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
//!
//! A job leaves its slot only once a poll shows it ended: a poll the remote
//! could not answer is asked again later, and a job whose poll failed
//! otherwise is told to stop and polled until it ends, so it can never land
//! after the work that replaces it (final review B8).

mod pace;
mod retry;
mod stop;
mod turns;

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use anyhow::Context;

use crate::engine::TransferProgress;
use crate::remote::{JobId, JobState, Remote, RemoteError};
use retry::Retry;
use stop::Stopping;
use turns::Turns;

/// A small upload batch holds at most this many blobs...
pub(crate) const BATCH_BLOBS: usize = 500;
/// ...and at most this many bytes, unless its one blob is bigger.
pub(crate) const BATCH_BYTES: u64 = 16 * 1024 * 1024;

/// One of the six slots. Each runs one job at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Slot {
    ControlUp,
    SmallUp,
    LargeUp,
    ControlDown,
    SmallDown,
    LargeDown,
    /// Listings that grow with the remote: a genesis's legacy tree (M6.2),
    /// a catch-up's stream log (M7.5, M7.6 B9) and repair's stream logs
    /// (M7.6 B11), one at a time in first-come turns (`turns`), apart from
    /// the control slot so discover cycles go on meanwhile.
    Listing,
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
    /// The job failed, or its poll did and the job was told to stop. Start
    /// the work again: the slot is free once the job has ended.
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
    /// The remote's generation when the job started.
    generation: String,
    /// Set once the job's poll failed: no pump polls it, and it keeps its
    /// slot until a poll shows it ended.
    stopping: Option<Stopping>,
}

/// The slots, their running jobs and the per-object retry times.
pub(crate) struct Transfers {
    large_threshold: u64,
    running: BTreeMap<Slot, Running>,
    retries: BTreeMap<String, Retry>,
    /// Busy slots a pump is waiting for in this step. A pump that would
    /// keep the slot busy (discover, fetch after fetch) yields it once its
    /// job ends.
    wanted: BTreeSet<Slot>,
    /// First-come turns for a shared slot. Unlike `wanted`, they outlive
    /// the step.
    turns: Turns,
    /// The remote's generation, when it was read during this step.
    generation: Option<String>,
    /// Test hook: every poll asks the remote, so a run does not depend on
    /// how much wall-clock time passed between steps.
    unpaced: bool,
    /// Where diagnostic lines go.
    log: crate::log::LogSink,
}

impl std::fmt::Debug for Transfers {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Transfers")
            .field("large_threshold", &self.large_threshold)
            .field("running", &self.running)
            .field("retries", &self.retries)
            .field("wanted", &self.wanted)
            .field("turns", &self.turns)
            .field("generation", &self.generation)
            .field("unpaced", &self.unpaced)
            .finish_non_exhaustive()
    }
}

impl Transfers {
    #[cfg(test)]
    pub fn new(large_threshold: u64) -> Self {
        Self::new_with_log(large_threshold, crate::log::noop_sink())
    }

    pub fn new_with_log(large_threshold: u64, log: crate::log::LogSink) -> Self {
        Self {
            large_threshold,
            running: BTreeMap::new(),
            retries: BTreeMap::new(),
            wanted: BTreeSet::new(),
            turns: Turns::default(),
            generation: None,
            unpaced: false,
            log,
        }
    }

    /// Record one diagnostic line through the transfers' sink.
    pub(crate) fn log(&self, line: &str) {
        crate::log::log_line(&self.log, line);
    }

    /// Polls every running job on every step, for deterministic tests.
    pub const fn set_unpaced(&mut self, unpaced: bool) {
        self.unpaced = unpaced;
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

    /// Starts a step: wants from the last step are dropped (a pump that
    /// still waits asks again), a waiter that did not ask during the last
    /// step leaves its queue, and the generation is read again before the
    /// next job starts.
    pub fn begin_step(&mut self) {
        self.wanted.clear();
        self.turns.begin_step();
        self.generation = None;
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
        let generation = self.generation(remote)?;
        let job = start(remote)
            .inspect_err(|error| {
                self.log(&format!(
                    "brain-sync transfer: starting {label} in {slot:?} failed: {error}"
                ));
            })
            .with_context(|| format!("starting the transfer of {label}"))?;
        self.log(&format!(
            "brain-sync transfer: started {label} in {slot:?} job={job:?} total={total:?}"
        ));
        self.wanted.remove(&slot);
        self.turns.leave(slot, &label);
        self.running.insert(
            slot,
            Running {
                job,
                label,
                bytes: 0,
                total,
                next_poll: Instant::now(),
                interval: Duration::ZERO,
                generation,
                stopping: None,
            },
        );
        Ok(Some(job))
    }

    /// Polls `job` when it is due. A finished or failed job leaves its slot.
    /// A poll the remote could not answer is asked again later; a job whose
    /// poll failed otherwise is told to stop and leaves its slot once it has
    /// ended.
    pub fn poll(&mut self, remote: &dyn Remote, job: JobId) -> Poll {
        let sink = std::sync::Arc::clone(&self.log);
        let Some(slot) = self.slot_of(job) else {
            return Poll::Lost;
        };
        let Some(running) = self.running.get_mut(&slot) else {
            return Poll::Lost;
        };
        let now = Instant::now();
        if !self.unpaced && now < running.next_poll {
            return Poll::Running;
        }
        let state = remote.job(job);
        let label = running.label.clone();
        match state {
            Ok(JobState::Running { bytes, total }) => {
                running.bytes = bytes;
                running.total = total.or(running.total);
                running.pace(slot, now);
                Poll::Running
            }
            Ok(JobState::Done) => {
                crate::log::log_line(&sink, &format!("brain-sync transfer: {label} done"));
                self.running.remove(&slot);
                Poll::Done
            }
            Ok(JobState::Failed(text)) => {
                crate::log::log_line(
                    &sink,
                    &format!("brain-sync transfer: {label} failed: {text}"),
                );
                self.running.remove(&slot);
                Poll::Failed(anyhow::anyhow!("the transfer of {label} failed: {text}"))
            }
            // The job may still run, and may still land: it keeps its slot.
            Err(RemoteError::Unavailable(text)) => {
                crate::log::log_line(
                    &sink,
                    &format!("brain-sync transfer: polling {label} unavailable: {text}"),
                );
                running.pace(slot, now);
                Poll::Running
            }
            Err(error) => {
                crate::log::log_line(
                    &sink,
                    &format!("brain-sync transfer: polling {label} failed: {error}"),
                );
                // An immutable violation is how a job ends (contract 5.6).
                // Any other error says nothing of the job.
                if matches!(error, RemoteError::Immutable(_)) {
                    self.running.remove(&slot);
                } else {
                    self.stop(remote, slot, now);
                }
                Poll::Failed(
                    anyhow::Error::new(error).context(format!("polling the transfer of {label}")),
                )
            }
        }
    }

    /// Forgets every tracked job started under another generation of the
    /// remote than the current one. Asks the remote only when a poll is due.
    pub fn check_generation(&mut self, remote: &dyn Remote) -> anyhow::Result<()> {
        let now = Instant::now();
        if !self.unpaced && self.running.values().all(|running| now < running.next_poll) {
            return Ok(());
        }
        let current = self.generation(remote)?;
        let before = self.running.len();
        self.running
            .retain(|_, running| running.generation == current);
        let dropped = before - self.running.len();
        if dropped > 0 {
            self.log(&format!(
                "brain-sync transfer: the remote generation changed; forgetting {dropped} job(s) to restart their work"
            ));
        }
        Ok(())
    }

    /// The remote's generation, read at most once per step.
    fn generation(&mut self, remote: &dyn Remote) -> anyhow::Result<String> {
        if let Some(known) = &self.generation {
            return Ok(known.clone());
        }
        let current = remote
            .generation()
            .context("reading the remote's generation")?;
        self.generation = Some(current.clone());
        Ok(current)
    }

    /// Cancels every running job, best effort, and forgets them.
    pub fn shutdown(&mut self, remote: &dyn Remote) {
        let running: Vec<Running> = std::mem::take(&mut self.running).into_values().collect();
        if !running.is_empty() {
            self.log(&format!(
                "brain-sync transfer: cancelling {} running job(s) at shutdown",
                running.len()
            ));
        }
        for job in running {
            if let Err(error) = remote.cancel(job.job) {
                self.log(&format!(
                    "brain-sync transfer: cancelling {} at shutdown failed: {error}",
                    job.label
                ));
            }
        }
        self.generation = None;
    }

    /// The slot of `job`, unless it is being stopped: no pump polls it then.
    fn slot_of(&self, job: JobId) -> Option<Slot> {
        self.running
            .iter()
            .find(|(_, running)| running.job == job && running.stopping.is_none())
            .map(|(slot, _)| *slot)
    }
}

/// True when a small upload batch of `taken` blobs and `bytes` bytes may
/// take one more of `len` bytes: at most [`BATCH_BLOBS`] blobs and
/// [`BATCH_BYTES`] bytes, and always a first one.
pub(crate) const fn fits_batch(taken: usize, bytes: u64, len: u64) -> bool {
    taken == 0 || (taken < BATCH_BLOBS && bytes.saturating_add(len) <= BATCH_BYTES)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::remote::PutMode;
    use crate::testing::MemoryRemote;

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn a_batch_stops_at_500_blobs_or_16_mib() {
        assert!(fits_batch(0, 0, 20 * MIB), "always the first");
        assert!(fits_batch(499, 499, 1));
        assert!(!fits_batch(500, 500, 1));
        assert!(fits_batch(1, 10 * MIB, 6 * MIB));
        assert!(!fits_batch(1, 10 * MIB, 6 * MIB + 1));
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
    fn a_job_started_after_a_restart_survives_the_generation_check() {
        let remote = MemoryRemote::new();
        remote.hold("heads/");
        let mut transfers = Transfers::new(1024);
        transfers.begin_step();
        let old = put(&mut transfers, &remote, Slot::ControlUp).expect("a free slot");
        transfers.begin_step();
        remote.bump_generation();
        let new = put(&mut transfers, &remote, Slot::SmallUp).expect("a free slot");
        transfers.begin_step();
        transfers
            .check_generation(&remote)
            .expect("a new generation");
        assert!(matches!(transfers.poll(&remote, old), Poll::Lost));
        assert!(matches!(transfers.poll(&remote, new), Poll::Running));
    }

    #[test]
    fn an_unpaced_slot_polls_its_job_every_time() {
        let remote = MemoryRemote::new();
        remote.hold("heads/");
        let mut transfers = Transfers::new(1024);
        transfers.set_unpaced(true);
        let job = put(&mut transfers, &remote, Slot::ControlUp).expect("a free slot");
        assert!(matches!(transfers.poll(&remote, job), Poll::Running));
        remote.release("heads/");
        assert!(matches!(transfers.poll(&remote, job), Poll::Done));
    }

    #[test]
    fn an_immutable_violation_frees_its_slot_without_a_stop() {
        let remote = MemoryRemote::new();
        let dir = tempfile::tempdir().expect("scratch");
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        fs::write(&old, "old").expect("write");
        fs::write(&new, "new").expect("write");
        let first = remote
            .start_put(&old, "format.json", PutMode::Immutable)
            .expect("put");
        assert_eq!(remote.job(first), Ok(JobState::Done));
        let mut transfers = Transfers::new(1024);
        let job = transfers
            .start(
                &remote,
                Slot::ControlUp,
                "format.json".to_owned(),
                None,
                |remote| remote.start_put(&new, "format.json", PutMode::Immutable),
            )
            .expect("start")
            .expect("a free slot");
        remote.fail_cancels(u32::MAX);
        assert!(matches!(transfers.poll(&remote, job), Poll::Failed(_)));
        assert!(transfers.free(Slot::ControlUp), "the job ended");
    }

    #[test]
    fn a_stop_of_a_job_the_remote_does_not_know_frees_its_slot() {
        let remote = MemoryRemote::new();
        remote.hold("heads/");
        let mut transfers = Transfers::new(1024);
        transfers.set_unpaced(true);
        let job = put(&mut transfers, &remote, Slot::ControlUp).expect("a free slot");
        remote.fail_polls("heads/", 1, RemoteError::Other("garbled".to_owned()));
        remote.fail_cancels(1);
        assert!(matches!(transfers.poll(&remote, job), Poll::Failed(_)));
        assert!(
            !transfers.free(Slot::ControlUp),
            "the stop is not confirmed"
        );
        // The daemon forgot its jobs; this check does not read the generation.
        remote.bump_generation();
        transfers.stop_failed(&remote);
        assert!(transfers.free(Slot::ControlUp));
    }

    #[test]
    fn a_want_lasts_one_step() {
        let mut transfers = Transfers::new(1024);
        transfers.want(Slot::ControlDown);
        assert!(transfers.wanted(Slot::ControlDown));
        transfers.begin_step();
        assert!(!transfers.wanted(Slot::ControlDown));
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
        transfers.begin_step();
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
        assert_eq!(remote.keys().len(), 0);
    }
}
