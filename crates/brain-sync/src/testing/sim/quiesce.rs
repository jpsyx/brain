//! Quiescence: every hold released, every fault and hook cleared, then
//! every replica run to settled, round after round, until a whole round does
//! nothing.

use std::time::{Duration, Instant};

use anyhow::bail;

use super::world::{World, base_hooks, summary};
use crate::engine::{Capture, StepReport, Work};

/// The most rounds before the world is said not to converge.
const ROUNDS: usize = 20;
/// The most steps one replica may take to settle.
const MAX_STEPS: usize = 5_000;
/// How long one replica may take to settle before the run calls it stuck.
const LIVENESS: Duration = Duration::from_secs(60);
/// Longer than any retry wait (60 s), so every object waiting after a
/// failed transfer is due again.
const RETRIES_DUE_MS: i64 = 120_000;

pub(super) fn quiesce(world: &mut World) -> anyhow::Result<()> {
    for prefix in std::mem::take(&mut world.held) {
        world.remote.release(prefix);
    }
    world.remote.fail_next(0);
    for node in &mut world.nodes {
        node.engine().set_test_hooks(base_hooks());
    }
    world.advance(RETRIES_DUE_MS);
    for round in 0..ROUNDS {
        let mut quiet = true;
        for replica in 0..world.nodes.len() {
            let report = settle(world, replica)?;
            world.say(&format!(
                "quiesce round {round}, replica {replica}: {}",
                summary(&report)
            ));
            quiet &= report.captured == 0
                && report.published == 0
                && report.discovered == 0
                && report.applied.is_empty();
        }
        if quiet {
            return Ok(());
        }
    }
    bail!("the world did not quiesce in {ROUNDS} rounds")
}

/// Steps `replica` until settled, as `Engine::run_until_settled` does but
/// without its pause between steps: no job here waits on wall-clock time.
fn settle(world: &mut World, replica: usize) -> anyhow::Result<StepReport> {
    let started = Instant::now();
    let mut total = StepReport::default();
    let mut work = Work::all();
    for _ in 0..MAX_STEPS {
        let report = world.try_step(replica, work)?;
        total.captured += report.captured;
        total.published += report.published;
        total.discovered += report.discovered;
        total.applied.extend(report.applied);
        total.deferred = report.deferred;
        total.in_flight = report.in_flight;
        if report.settled {
            total.settled = true;
            return Ok(total);
        }
        if started.elapsed() > LIVENESS {
            break;
        }
        work = Work {
            capture: Capture::Hints,
            discover: false,
            ..Work::all()
        };
    }
    bail!("replica {replica} did not settle: {}", summary(&total))
}
