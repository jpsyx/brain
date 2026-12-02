//! Transfer slots (design D11, plan unit M2.5): control, small and large, for
//! uploads and for downloads, one job each, and one for a genesis's legacy
//! listing (M6.2). Control carries `format.json`,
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

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use anyhow::Context;

use crate::engine::TransferProgress;
use crate::remote::{JobId, JobState, Remote, RemoteError};

/// A small upload batch holds at most this many blobs...
pub(crate) const BATCH_BLOBS: usize = 500;
/// ...and at most this many bytes, unless its one blob is bigger.
pub(crate) const BATCH_BYTES: u64 = 16 * 1024 * 1024;

const FIRST_SHORT_INTERVAL: Duration = Duration::from_millis(25);
const MAX_SHORT_INTERVAL: Duration = Duration::from_millis(100);
const FIRST_LARGE_INTERVAL: Duration = Duration::from_millis(50);
const MAX_LARGE_INTERVAL: Duration = Duration::from_secs(1);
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
    /// The legacy tree's listing during a genesis (M6.2), apart from the
    /// control slot so discover cycles go on meanwhile.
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

/// How far the stop of a job whose poll failed has gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stopping {
    /// The remote has not taken the stop yet: ask again.
    Unsent,
    /// The remote took it. rclone ends the job only when it notices, and
    /// the upload may land meanwhile: poll until it ends.
    Sent,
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
    /// Busy slots a pump is waiting for in this step. A pump that would
    /// keep the slot busy (discover, fetch after fetch) yields it once its
    /// job ends.
    wanted: BTreeSet<Slot>,
    /// The remote's generation, when it was read during this step.
    generation: Option<String>,
    /// Test hook: every poll asks the remote, so a run does not depend on
    /// how much wall-clock time passed between steps.
    unpaced: bool,
}

impl Transfers {
    pub fn new(large_threshold: u64) -> Self {
        Self {
            large_threshold,
            running: BTreeMap::new(),
            retries: BTreeMap::new(),
            wanted: BTreeSet::new(),
            generation: None,
            unpaced: false,
        }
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
    /// still waits asks again), and the generation is read again before the
    /// next job starts.
    pub fn begin_step(&mut self) {
        self.wanted.clear();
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
                self.running.remove(&slot);
                Poll::Done
            }
            Ok(JobState::Failed(text)) => {
                self.running.remove(&slot);
                Poll::Failed(anyhow::anyhow!("the transfer of {label} failed: {text}"))
            }
            // The job may still run, and may still land: it keeps its slot.
            Err(RemoteError::Unavailable(_)) => {
                running.pace(slot, now);
                Poll::Running
            }
            Err(error) => {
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

    /// Moves on the stop of each job whose poll failed, when it is due: asks
    /// again for a stop the remote has not taken, or polls a job told to stop
    /// until it ends. Never the step's error: the failed poll was.
    pub fn stop_failed(&mut self, remote: &dyn Remote) {
        let now = Instant::now();
        let due: Vec<Slot> = self
            .running
            .iter()
            .filter(|(_, running)| {
                running.stopping.is_some() && (self.unpaced || now >= running.next_poll)
            })
            .map(|(slot, _)| *slot)
            .collect();
        for slot in due {
            self.stop(remote, slot, now);
        }
    }

    /// Tells the job in `slot` to stop, unless the remote took that already,
    /// then polls it. Its slot is free once it has ended, or once the remote
    /// does not know it; until then it is held.
    fn stop(&mut self, remote: &dyn Remote, slot: Slot, now: Instant) {
        let Some(running) = self.running.get_mut(&slot) else {
            return;
        };
        if running.stopping != Some(Stopping::Sent) {
            match remote.cancel(running.job) {
                Ok(()) => running.stopping = Some(Stopping::Sent),
                Err(RemoteError::NotFound(_)) => {
                    self.running.remove(&slot);
                    return;
                }
                Err(_) => {
                    running.stopping = Some(Stopping::Unsent);
                    running.pace(slot, now);
                    return;
                }
            }
        }
        // A job that ends `Done` landed before its slot is free, so before
        // the work that replaces it starts.
        let ended = matches!(
            remote.job(running.job),
            Ok(JobState::Done | JobState::Failed(_))
                | Err(RemoteError::Immutable(_) | RemoteError::NotFound(_))
        );
        if ended {
            self.running.remove(&slot);
        } else {
            running.pace(slot, now);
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
        self.running
            .retain(|_, running| running.generation == current);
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
        for running in std::mem::take(&mut self.running).into_values() {
            let _ = remote.cancel(running.job);
        }
        self.generation = None;
    }

    /// When `object`, waiting after a failed transfer, may be tried again.
    pub fn retry_at(&self, object: &str) -> Option<i64> {
        self.retries.get(object).map(|retry| retry.at_ms)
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

    /// The slot of `job`, unless it is being stopped: no pump polls it then.
    fn slot_of(&self, job: JobId) -> Option<Slot> {
        self.running
            .iter()
            .find(|(_, running)| running.job == job && running.stopping.is_none())
            .map(|(slot, _)| *slot)
    }
}

impl Running {
    /// Polls again after the slot's next interval.
    fn pace(&mut self, slot: Slot, now: Instant) {
        self.interval = next_interval(slot, self.interval);
        self.next_poll = now + self.interval;
    }
}

/// How long to wait after a poll that found the job running.
///
/// Control and small slots carry short jobs (tens of milliseconds to a couple
/// of seconds), so capping their poll interval at 100 ms avoids adding
/// hundreds of milliseconds of overshoot after a job finishes. Large slots and
/// legacy listings back off to 1 s so long transfers do not accumulate daemon
/// job entries.
fn next_interval(slot: Slot, previous: Duration) -> Duration {
    let (first, max) = match slot {
        Slot::ControlUp | Slot::ControlDown | Slot::SmallUp | Slot::SmallDown => {
            (FIRST_SHORT_INTERVAL, MAX_SHORT_INTERVAL)
        }
        Slot::LargeUp | Slot::LargeDown | Slot::Listing => {
            (FIRST_LARGE_INTERVAL, MAX_LARGE_INTERVAL)
        }
    };
    if previous.is_zero() {
        first
    } else {
        (previous * 2).min(max)
    }
}

/// How long an object waits after its `failures`-th failed transfer.
fn retry_delay_ms(failures: u32) -> i64 {
    let doublings = failures.saturating_sub(1).min(16);
    (FIRST_RETRY_MS << doublings).min(MAX_RETRY_MS)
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
    fn a_retry_waits_one_second_then_doubles_to_a_minute() {
        let delays: Vec<i64> = (1..=8).map(retry_delay_ms).collect();
        assert_eq!(
            delays,
            vec![1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000]
        );
        assert_eq!(retry_delay_ms(u32::MAX), 60_000);
    }

    #[test]
    fn short_slots_cap_poll_interval_at_100_ms_while_large_slots_back_off_to_1_s() {
        let step = |slot: Slot, n: usize| {
            let mut interval = Duration::ZERO;
            let mut out = Vec::new();
            for _ in 0..n {
                interval = next_interval(slot, interval);
                out.push(interval.as_millis());
            }
            out
        };
        assert_eq!(step(Slot::ControlUp, 5), vec![25, 50, 100, 100, 100]);
        assert_eq!(step(Slot::SmallUp, 5), vec![25, 50, 100, 100, 100]);
        assert_eq!(step(Slot::ControlDown, 5), vec![25, 50, 100, 100, 100]);
        assert_eq!(step(Slot::SmallDown, 5), vec![25, 50, 100, 100, 100]);
        assert_eq!(
            step(Slot::LargeUp, 7),
            vec![50, 100, 200, 400, 800, 1_000, 1_000]
        );
        assert_eq!(
            step(Slot::LargeDown, 7),
            vec![50, 100, 200, 400, 800, 1_000, 1_000]
        );
        assert_eq!(
            step(Slot::Listing, 7),
            vec![50, 100, 200, 400, 800, 1_000, 1_000]
        );
    }

    #[test]
    fn a_batch_stops_at_500_blobs_or_16_mib() {
        assert!(fits_batch(0, 0, 20 * MIB), "always the first");
        assert!(fits_batch(499, 499, 1));
        assert!(!fits_batch(500, 500, 1));
        assert!(fits_batch(1, 10 * MIB, 6 * MIB));
        assert!(!fits_batch(1, 10 * MIB, 6 * MIB + 1));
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
        assert!(remote.keys().is_empty());
    }
}
