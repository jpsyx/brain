//! Timing helpers for the opt-in B2 harness (plan unit M1.8). Real B2 answers
//! in hundreds of milliseconds, so jobs are polled with a short backoff, not a
//! tight loop. Everything here asserts on behavior only; durations are
//! reported, never checked.

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use brain_sync::remote::{JobId, JobState, Remote, RemoteError};
use brain_sync::{Digest, StepReport, Work};
use sha2::{Digest as _, Sha256};

use super::replica::Replica;

/// How long one job or one engine settle may take on real B2.
pub const LIVENESS: Duration = Duration::from_secs(120);
/// The first poll comes soon; later ones back off to this.
const FIRST_POLL: Duration = Duration::from_millis(10);
const MAX_POLL: Duration = Duration::from_millis(50);
/// The engine loop's pause between steps.
const STEP_PAUSE: Duration = Duration::from_millis(20);

/// Polls a started job until it ends: `Ok(Done)`, `Ok(Failed)`, or the error
/// it ended with. Panics when it outlives `LIVENESS`.
pub fn wait_job(
    remote: &dyn Remote,
    started: Result<JobId, RemoteError>,
) -> Result<JobState, RemoteError> {
    let id = started?;
    let deadline = Instant::now() + LIVENESS;
    let mut pause = FIRST_POLL;
    loop {
        match remote.job(id)? {
            JobState::Running { .. } => {
                assert!(Instant::now() < deadline, "job {id:?} still running");
                thread::sleep(pause);
                pause = (pause * 2).min(MAX_POLL);
            }
            ended => return Ok(ended),
        }
    }
}

/// Like `wait_job`, and panics unless the job ends `Done`.
pub fn done(remote: &dyn Remote, started: Result<JobId, RemoteError>, what: &str) {
    let ended = wait_job(remote, started);
    assert_eq!(ended, Ok(JobState::Done), "{what}");
}

/// Steps the engine until it settles, pausing `STEP_PAUSE` between steps.
pub fn settle(replica: &mut Replica, work: Work) -> StepReport {
    let deadline = Instant::now() + LIVENESS;
    let mut total = StepReport::default();
    let mut pass = work;
    loop {
        let report = replica.engine.step(&pass).expect("an engine step");
        total.captured += report.captured;
        total.published += report.published;
        total.discovered += report.discovered;
        total.applied.extend(report.applied);
        if report.settled {
            return total;
        }
        assert!(Instant::now() < deadline, "the engine did not settle");
        thread::sleep(STEP_PAUSE);
        pass.discover = false;
    }
}

/// How long `f` took.
pub fn time<T>(f: impl FnOnce() -> T) -> (Duration, T) {
    let start = Instant::now();
    let out = f();
    (start.elapsed(), out)
}

/// The median of an odd number of samples.
#[must_use]
pub fn median(mut samples: Vec<Duration>) -> Duration {
    assert!(!samples.is_empty(), "no samples");
    samples.sort();
    samples[samples.len() / 2]
}

/// Whole milliseconds, for the printed table.
#[must_use]
pub fn ms(duration: Duration) -> u128 {
    duration.as_millis()
}

#[must_use]
pub fn sha256(bytes: &[u8]) -> Digest {
    Digest(Sha256::digest(bytes).into())
}

/// `len` bytes that differ for every `seed`, so no two blobs collide.
#[must_use]
pub fn content(seed: &str, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 64);
    let mut block = Sha256::digest(seed.as_bytes());
    while out.len() < len {
        out.extend_from_slice(&block);
        block = Sha256::digest(block);
    }
    out.truncate(len);
    out
}

/// Writes `bytes` into the staging objects directory under its object name
/// (`<aa>/<hex>`) and returns that name.
pub fn stage_object(staging: &Path, bytes: &[u8]) -> String {
    let key = brain_sync::layout::object(&sha256(bytes));
    let name = key
        .strip_prefix("objects/")
        .expect("an object key")
        .to_owned();
    let path = staging.join(&name);
    fs::create_dir_all(path.parent().expect("a parent")).expect("create the object directory");
    fs::write(&path, bytes).expect("stage an object");
    name
}
