//! Polls during a sliced catch-up (M7.6 B9, slice review I1). The runner reads
//! `checked` as "the poll it asked for completed" and schedules its next poll
//! from it, so a cycle the engine starts by itself for a catch-up's next
//! slice must not report it: polls keep their cadence however long a
//! catch-up runs, and each one retries the parked blobs. The runner's polls
//! are modelled with the real scheduler on a virtual clock, one second per
//! step, and every step polls every job, so a run repeats exactly. Tests
//! wait for conditions, never for time.

mod support;

use std::time::Duration;

use brain_sync::ledger::PendingKind;
use brain_sync::scheduler::{ScheduleEvent, ScheduleState, Timing, schedule};
use brain_sync::testing::{Hooks, MemoryRemote};
use brain_sync::{StepReport, Work};
use support::lagging::{cursor, far_ahead, published, quiet, replica};
use support::replica::{T0, upload, wait_until};
use support::runner::object_key;

/// The runner's polls (`runner/serve.rs`): one starts when the scheduler
/// says it is due and none runs, a `checked` step completes it, and a
/// discover error fails it.
struct Polls {
    schedule: ScheduleState,
    now: Duration,
    polling: bool,
    discovered: usize,
}

impl Polls {
    /// A runner whose poll just completed and found changes.
    fn just_polled() -> Self {
        let now = Duration::ZERO;
        let started = ScheduleState::new(Timing::new(Duration::from_secs(3)));
        let started = schedule(&started, ScheduleEvent::RunnerStarted { now });
        let polled = ScheduleEvent::Polled {
            now,
            remote_changes: true,
            jitter: Duration::ZERO,
        };
        Self {
            schedule: schedule(&started, polled),
            now,
            polling: false,
            discovered: 0,
        }
    }

    /// The next step's work: a poll when one is due.
    fn work(&mut self) -> Work {
        let poll = !self.polling && self.schedule.poll_due(self.now);
        self.polling |= poll;
        Work {
            discover: poll,
            ..quiet()
        }
    }

    fn stepped(&mut self, report: &StepReport) {
        assert_eq!(report.discover_error, None);
        self.discovered += report.discovered;
        if report.checked {
            let event = ScheduleEvent::Polled {
                now: self.now,
                remote_changes: std::mem::take(&mut self.discovered) > 0,
                jitter: Duration::ZERO,
            };
            self.schedule = schedule(&self.schedule, event);
            self.polling = false;
        }
        self.now += Duration::from_secs(1);
    }
}

#[test]
fn a_poll_retries_a_parked_blob_during_a_sliced_catch_up() {
    let remote = MemoryRemote::new();
    let mut b = replica(&remote, "hw-b");
    b.sync();
    let mut x = published(&remote, "hw-x", "w.md");
    let a = far_ahead(&remote, "hw-a");
    let a_stream = a.engine.ledger().stream();
    x.write("x.md", "x.md\n", T0);
    x.sync();
    let key = object_key("x.md\n");
    remote.remove(&key);
    b.engine.set_test_hooks(Hooks {
        catch_up_slice: Some(2),
        unpaced_polls: true,
        ..Hooks::default()
    });

    // A poll hands the far stream over, its listing held, and x.md parks.
    remote.hold("list:");
    let mut work = Work::all();
    wait_until(|| {
        b.engine.step(&work).expect("a step");
        work = quiet();
        b.engine
            .pending()
            .expect("the pending rows")
            .iter()
            .any(|row| row.path == "x.md" && row.kind == PendingKind::MissingObject)
    });
    upload(&remote, &key, b"x.md\n");

    // From now on only the runner's polls ask for cycles.
    remote.release("list:");
    let mut polls = Polls::just_polled();
    wait_until(|| {
        let work = polls.work();
        let report = b.engine.step(&work).expect("a step");
        polls.stepped(&report);
        b.read("x.md").is_some()
    });
    assert!(
        cursor(&b, a_stream) < 70,
        "a poll retried x.md before the catch-up ended"
    );
}
