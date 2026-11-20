//! The multi-replica simulation (plan unit M3.5, design 6 and 1).
//!
//! A seeded world of 2 to 4 replicas on one [`MemoryRemote`] runs 200 random
//! operations: file and table edits, partial steps, holds, injected
//! failures, crashes and clock moves. It then quiesces and checks five
//! invariants: identical trees, identical candidates equal to the oracle,
//! every revision published exactly once, no saved edit lost, and nothing
//! resurrected. The seed fixes the operations; replica and stream ids are
//! still random, so a tie between two edits can break either way on a
//! replay.
//!
//! [`MemoryRemote`]: crate::testing::MemoryRemote

mod edits;
mod invariants;
mod ops;
mod quiesce;
mod user;
mod workspace;
mod world;

use std::fmt;
use std::path::Path;

use ops::Op;
use world::World;

/// How many random operations a run makes before it quiesces.
pub const OPERATIONS: usize = 200;

/// A run that broke an invariant, or could not finish.
#[derive(Clone, Debug)]
pub struct Failure {
    pub seed: u64,
    pub message: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "seed {} failed (replay: SIM_SEED={} cargo test -p brain-sync --test simulation replay -- --nocapture): {}",
            self.seed, self.seed, self.message
        )
    }
}

impl std::error::Error for Failure {}

/// Runs seed `seed` in fresh directories under `base`. With `trace`, prints
/// every operation and what it did.
///
/// # Errors
///
/// A [`Failure`] naming the seed when an invariant does not hold, the world
/// does not quiesce, or a step fails for a reason the run did not inject.
pub fn run(seed: u64, base: &Path, trace: bool) -> Result<(), Failure> {
    let fail = |message: String| Failure { seed, message };
    let mut world = World::new(seed, base, trace).map_err(|error| fail(format!("{error:#}")))?;
    world.say(&format!(
        "seed {seed}: {} replicas, skews {:?} ms",
        world.nodes.len(),
        world.nodes.iter().map(|node| node.skew).collect::<Vec<_>>()
    ));
    for index in 0..OPERATIONS {
        let op = Op::pick(&mut world.rng, world.nodes.len());
        let note = world
            .apply(index, &op)
            .map_err(|error| fail(format!("operation {index} ({op}): {error:#}")))?;
        world.say(&format!("op {index}: {op}{note}"));
    }
    if let Some(error) = world.unexpected.first() {
        return Err(fail(format!("a step failed unexpectedly: {error}")));
    }
    quiesce::quiesce(&mut world).map_err(|error| fail(format!("quiescence: {error:#}")))?;
    invariants::check(&world).map_err(|error| fail(format!("{error:#}")))
}
