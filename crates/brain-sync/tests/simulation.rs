//! The multi-replica simulation (plan unit M3.5, design 6): random edits,
//! partial steps, holds, failures, crashes and clock skew across 2 to 4
//! replicas, then the five invariants at quiescence. Seeds run on all cores;
//! a failure names its seed and the command that replays it.

use std::panic::{self, AssertUnwindSafe};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use brain_sync::testing::sim;

/// Runs `first..=last` on every core. Returns each failure's message.
fn run_seeds(first: u64, last: u64) -> Vec<String> {
    let next = AtomicU64::new(first);
    let failures = Mutex::new(Vec::new());
    let threads = thread::available_parallelism().map_or(4, std::num::NonZero::get);
    thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::SeqCst);
                    if seed > last {
                        break;
                    }
                    if let Err(message) = run_one(seed, false) {
                        failures.lock().expect("the failure list").push(message);
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().expect("the failure list");
    failures.sort();
    failures
}

/// One seed in its own directory. A panic in the engine is a failure of
/// that seed.
fn run_one(seed: u64, trace: bool) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|error| format!("seed {seed}: {error}"))?;
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| sim::run(seed, dir.path(), trace)));
    match outcome {
        Ok(Ok(())) => Ok(()),
        Ok(Err(failure)) => Err(failure.to_string()),
        Err(cause) => {
            let text = cause
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| cause.downcast_ref::<&str>().map(|text| (*text).to_owned()))
                .unwrap_or_default();
            Err(format!("seed {seed} panicked: {text}"))
        }
    }
}

fn assert_all_pass(first: u64, last: u64) {
    let failures = run_seeds(first, last);
    assert!(
        failures.is_empty(),
        "{} of {} seeds failed:\n{}",
        failures.len(),
        last - first + 1,
        failures.join("\n")
    );
}

#[test]
fn seeds_1_to_100() {
    assert_all_pass(1, 100);
}

/// Replays the seed in `SIM_SEED` (seed 1 without it), printing every
/// operation.
#[test]
fn replay() {
    let seed = std::env::var("SIM_SEED")
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(1);
    if let Err(message) = run_one(seed, true) {
        panic!("{message}");
    }
}

#[test]
#[ignore = "the soak: seeds 1 to 5,000, run in release"]
fn soak() {
    assert_all_pass(1, 5_000);
}
