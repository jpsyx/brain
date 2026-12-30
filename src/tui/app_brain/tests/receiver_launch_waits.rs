//! A job that may not start its agent yet loses no attempt, however long it waits.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::ownership_gates::{assert_held_phase, join_preparation};
use super::receiver_durable_support::{ReceiverClock, accept_email_job};
use super::receiver_recovery_authority::DueRecoveryFixture;
use super::*;
use crate::state::{ReceiverJob, ReceiverJobId, ReceiverJobState};
use crate::tui::app_brain::receiver::preparation::PreparationAuthority;
use crate::tui::receiver::{ClaimedReceiverRun, DurableReceiverRun, ReceiverRunIdentity};

/// Past the 30 second claim, and past the 120 second launch deadline.
const WAITS: [u64; 2] = [31, 121];
const PHASES: [Phase; 3] = [Phase::Claimed, Phase::Probing, Phase::Preparing];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Claimed,
    Probing,
    Preparing,
}

/// One job that a TUI in the ownership record has claimed.
struct Waiting<'a> {
    app: &'a mut App,
    db: &'a Db,
    clock: &'a ReceiverClock,
    job: ReceiverJobId,
    recovery: bool,
    record: PathBuf,
    launches: TransportRecording,
}

fn with_job(recovery: bool, check: impl FnOnce(&mut Waiting<'_>)) {
    let temporary = tempfile::tempdir().unwrap();
    if recovery {
        let mut fixture = DueRecoveryFixture::new(&temporary);
        let mine = attach_ownership(&mut fixture.app, &temporary);
        check(&mut Waiting::new(
            &mut fixture.app,
            &fixture.db,
            &fixture.clock,
            fixture.accepted.job_id(),
            recovery,
            mine.record_file().path.clone(),
        ));
        return;
    }
    let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let db = Db::open(app.context.workspace()).unwrap();
    let job = accept_email_job(&app, &db, "queued test message", 100).job_id();
    let record = mine.record_file().path.clone();
    check(&mut Waiting::new(
        &mut app, &db, &clock, job, recovery, record,
    ));
}

impl<'a> Waiting<'a> {
    fn new(
        app: &'a mut App,
        db: &'a Db,
        clock: &'a ReceiverClock,
        job: ReceiverJobId,
        recovery: bool,
        record: PathBuf,
    ) -> Self {
        app.brain.use_real_async_workers_for_test();
        let launches = TransportRecording::default();
        app.brain.replace_receiver_transport(launches.transport());
        Self {
            app,
            db,
            clock,
            job,
            recovery,
            record,
            launches,
        }
    }

    fn enter(&mut self, phase: Phase) {
        if phase == Phase::Claimed {
            let identity = ReceiverRunIdentity::new(self.app.brain.instance());
            let now = self.clock.unix_ms();
            let (owner, expires) = (identity.instance(), now + 30_000);
            let claim = if self.recovery {
                self.db
                    .claim_next_receiver_recovery_run(owner, now, expires)
            } else {
                self.db.claim_next_receiver_run(owner, now, expires)
            };
            let claimed = ClaimedReceiverRun {
                claim: claim.unwrap().unwrap(),
                identity,
                freshness_ready: true,
            };
            self.app.receiver.store_durable_run(if self.recovery {
                DurableReceiverRun::RecoveryClaimed(claimed)
            } else {
                DurableReceiverRun::Claimed(claimed)
            });
            return;
        }
        self.app.tick_receiver();
        join_preparation(self.app, false, self.recovery);
        if phase == Phase::Preparing {
            self.app.tick_receiver();
            join_preparation(self.app, true, self.recovery);
        }
    }

    /// Time passes while the event loop runs.
    fn pass(&mut self, seconds: u64) {
        for _ in 0..seconds {
            self.clock.advance(Duration::from_secs(1));
            self.app.tick_receiver();
        }
    }

    fn lose_the_record(&mut self, body: impl FnOnce(&mut Self)) {
        let retained = self.record.with_extension("retained");
        std::fs::rename(&self.record, &retained).unwrap();
        body(self);
        std::fs::rename(retained, &self.record).unwrap();
    }

    /// The preparation has used its two minutes, which the test clock cannot do.
    fn spend_preparation_budget(&mut self) {
        let started = Instant::now()
            .checked_sub(Duration::from_secs(121))
            .unwrap();
        let mut run = self.app.receiver.take_durable_run();
        let (authority, handle) = match &mut run {
            DurableReceiverRun::Probing(run) => (&mut run.authority, run.handle),
            DurableReceiverRun::Preparing(run) => (&mut run.authority, run.handle),
            DurableReceiverRun::RecoveryProbing(run) => (&mut run.authority, run.handle),
            DurableReceiverRun::RecoveryPreparing(run) => (&mut run.authority, run.handle),
            _ => panic!("no preparation is running"),
        };
        *authority = PreparationAuthority::begin(handle.generation, started);
        self.app.receiver.store_durable_run(run);
    }

    fn stored(&self) -> ReceiverJob {
        self.db.receiver_job(self.job).unwrap().unwrap()
    }

    /// When the job's row was last written.
    fn stored_at(&self) -> i64 {
        rusqlite::Connection::open(self.app.context.state_db_path())
            .unwrap()
            .query_row(
                "SELECT updated_at_unix_ms FROM receiver_jobs WHERE job_id = ?1",
                [self.job.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    #[track_caller]
    fn assert_only_waiting(&self) {
        let job = self.stored();
        assert!(self.launches.launch_specs().is_empty());
        assert_ne!(job.state(), ReceiverJobState::Failed);
        assert_eq!(job.retry_count(), 0);
    }

    #[track_caller]
    fn assert_launches_once(&mut self) {
        let end = Instant::now() + Duration::from_secs(10);
        while self.launches.launch_specs().is_empty() || self.app.receiver.has_issued_receiver() {
            assert!(Instant::now() < end, "{:?}", self.stored().state());
            // A job that was given back is prepared again, which takes another.
            self.app
                .brain
                .replace_receiver_transport(self.launches.transport());
            self.app.tick_receiver();
            std::thread::yield_now();
        }
        assert_eq!(self.launches.launch_specs().len(), 1);
        let job = self.stored();
        assert_eq!(job.state(), ReceiverJobState::Launched);
        assert_eq!(job.retry_count(), 0);
    }
}

fn job_waits_without_a_server(recovery: bool) {
    for phase in PHASES {
        for seconds in WAITS {
            with_job(recovery, |waiting| {
                waiting.enter(phase);
                waiting.app.receiver.set_server_registered(false);
                waiting.pass(seconds);
                waiting.assert_only_waiting();
                let run = waiting.app.receiver.take_durable_run();
                assert!(matches!(run, DurableReceiverRun::Idle), "{phase:?}");
                waiting.app.receiver.set_server_registered(true);
                waiting.assert_launches_once();
            });
        }
    }
}

#[test]
fn an_ordinary_job_waits_out_a_missing_server_without_losing_an_attempt() {
    job_waits_without_a_server(false);
}

#[test]
fn a_recovery_waits_out_a_missing_server_without_failing() {
    job_waits_without_a_server(true);
}

/// `/restart` drops messages that still wait to start. A recovery had started.
#[test]
fn a_recovery_given_back_still_counts_as_started() {
    with_job(true, |waiting| {
        waiting.enter(Phase::Preparing);
        waiting.app.receiver.set_server_registered(false);
        waiting.pass(1);
        assert_eq!(
            waiting.stored().retry_from_state(),
            Some(ReceiverJobState::Accepted)
        );
    });
}

#[test]
fn a_job_given_back_says_that_the_server_is_gone() {
    with_job(false, |waiting| {
        waiting.enter(Phase::Claimed);
        waiting.app.receiver.set_server_registered(false);
        let logs = crate::logging::capture_logs(|| waiting.pass(2)).join("\n");
        assert_eq!(logs.matches("reason=server-gone").count(), 1, "{logs}");
        assert!(!logs.contains("receiver-disabled"), "{logs}");
    });
}

fn job_waits_without_a_record(recovery: bool) {
    for phase in PHASES {
        for seconds in WAITS {
            with_job(recovery, |waiting| {
                waiting.enter(phase);
                waiting.lose_the_record(|waiting| {
                    waiting.pass(seconds);
                    waiting.assert_only_waiting();
                    if phase != Phase::Claimed {
                        assert_held_phase(waiting.app, phase == Phase::Preparing, recovery);
                    }
                });
                waiting.assert_launches_once();
            });
        }
    }
}

#[test]
fn an_ordinary_job_waits_out_a_lost_record_without_losing_an_attempt() {
    job_waits_without_a_record(false);
}

#[test]
fn a_recovery_waits_out_a_lost_record_without_failing() {
    job_waits_without_a_record(true);
}

#[test]
fn a_preparation_that_ran_out_while_it_waited_starts_again_without_a_retry() {
    for recovery in [false, true] {
        for phase in [Phase::Probing, Phase::Preparing] {
            with_job(recovery, |waiting| {
                waiting.enter(phase);
                waiting.lose_the_record(|waiting| {
                    waiting.pass(121);
                    waiting.spend_preparation_budget();
                });
                waiting.assert_launches_once();
            });
        }
    }
}

/// The event loop ticks every 50 ms; a held run must not write on each one.
#[test]
fn a_held_run_renews_only_in_the_second_half_of_its_claim() {
    for recovery in [false, true] {
        for phase in PHASES {
            with_job(recovery, |waiting| {
                waiting.enter(phase);
                waiting.lose_the_record(|waiting| {
                    let mut written = waiting.stored_at();
                    let mut writes = 0;
                    // 40 seconds in 50 ms ticks: one write per 15 seconds.
                    for _ in 0..800 {
                        waiting.clock.advance(Duration::from_millis(50));
                        waiting.app.tick_receiver();
                        let at = waiting.stored_at();
                        writes += u32::from(at != written);
                        written = at;
                    }
                    assert_eq!(writes, 2, "{recovery} {phase:?}");
                    waiting.assert_only_waiting();
                });
            });
        }
    }
}

#[test]
fn a_held_run_whose_claim_ran_out_logs_the_miss_once() {
    for recovery in [false, true] {
        for phase in [Phase::Probing, Phase::Preparing] {
            with_job(recovery, |waiting| {
                waiting.enter(phase);
                waiting.lose_the_record(|waiting| {
                    waiting.clock.advance(Duration::from_secs(31));
                    let logs = crate::logging::capture_logs(|| waiting.pass(5)).join("\n");
                    let misses = logs.matches("site=hold-launch reason=cas-miss").count();
                    assert_eq!(misses, 1, "{recovery} {phase:?}: {logs}");
                });
            });
        }
    }
}
