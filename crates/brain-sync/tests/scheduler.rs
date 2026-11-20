//! The adaptive scheduler (M4.1). Every time is a `Duration` since the
//! runner started. Nothing sleeps.

use std::time::Duration;

use brain_sync::scheduler::{ScheduleEvent, ScheduleState, Timing, schedule};

fn sec(value: u64) -> Duration {
    Duration::from_secs(value)
}

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// Just before `deadline`.
fn before(deadline: Duration) -> Duration {
    deadline.saturating_sub(ms(1))
}

fn state() -> ScheduleState {
    ScheduleState::new(Timing::new(sec(3)))
}

fn apply(state: ScheduleState, events: &[ScheduleEvent]) -> ScheduleState {
    events
        .iter()
        .fold(state, |state, event| schedule(&state, *event))
}

const fn change(now: Duration) -> ScheduleEvent {
    ScheduleEvent::LocalChange { now }
}

const fn request(now: Duration, reconcile: bool) -> ScheduleEvent {
    ScheduleEvent::Requested { now, reconcile }
}

const fn frontends(now: Duration, count: usize) -> ScheduleEvent {
    ScheduleEvent::Frontends { now, count }
}

const fn polled(now: Duration, remote_changes: bool) -> ScheduleEvent {
    ScheduleEvent::Polled {
        now,
        remote_changes,
        jitter: Duration::ZERO,
    }
}

const fn started(now: Duration) -> ScheduleEvent {
    ScheduleEvent::PassStarted {
        now,
        reconcile: false,
    }
}

const fn reconciling(now: Duration) -> ScheduleEvent {
    ScheduleEvent::PassStarted {
        now,
        reconcile: true,
    }
}

const fn finished(now: Duration) -> ScheduleEvent {
    ScheduleEvent::PassFinished { now }
}

const fn failed(now: Duration) -> ScheduleEvent {
    ScheduleEvent::PassFailed {
        now,
        jitter: Duration::ZERO,
    }
}

#[test]
fn a_burst_of_changes_captures_once_after_the_debounce() {
    let state = apply(state(), &[change(sec(0)), change(ms(500)), change(sec(1))]);
    assert!(!state.capture_due(before(sec(4))));
    assert!(state.capture_due(sec(4)));
    let state = schedule(&state, started(sec(4)));
    assert!(!state.capture_due(sec(4)));
    assert!(!state.capture_due(sec(1_000)));
    let state = schedule(&state, finished(sec(5)));
    assert!(!state.capture_due(sec(1_000)));
}

#[test]
fn continuous_changes_still_capture_within_30_seconds() {
    let mut state = schedule(&state(), change(sec(0)));
    for now in 1..30 {
        state = schedule(&state, change(sec(now)));
        assert!(!state.capture_due(sec(now)));
    }
    assert!(!state.capture_due(before(sec(30))));
    assert!(state.capture_due(sec(30)));
}

#[test]
fn the_configured_debounce_is_honored_up_to_the_30_second_ceiling() {
    for (configured, due) in [(1, 1), (10, 10), (90, 30)] {
        let state = schedule(
            &ScheduleState::new(Timing::new(sec(configured))),
            change(sec(0)),
        );
        assert!(!state.capture_due(before(sec(due))));
        assert!(state.capture_due(sec(due)));
    }
}

#[test]
fn an_explicit_request_is_due_at_once() {
    let state = schedule(&state(), request(sec(10), false));
    assert!(state.capture_due(sec(10)));
    assert!(!state.reconcile_due(sec(10)), "only a sync or repair asks");

    let debounced = apply(state, &[started(sec(10)), change(sec(20))]);
    assert!(!debounced.capture_due(sec(21)));
    let state = schedule(&debounced, request(sec(21), true));
    assert!(state.capture_due(sec(21)), "a request skips the debounce");
    assert!(state.reconcile_due(sec(21)));
}

#[test]
fn changes_made_during_a_pass_stay_pending_after_it_finishes() {
    let state = apply(state(), &[change(sec(0)), started(sec(3)), change(sec(4))]);
    assert!(!state.capture_due(sec(6)));
    assert!(state.capture_due(sec(7)), "the new change is not taken");
    let state = schedule(&state, finished(sec(8)));
    assert!(state.capture_due(sec(8)));
}

#[test]
fn polling_follows_the_four_tiers() {
    let fresh = state();
    assert!(fresh.poll_due(sec(0)), "the first poll is at once");

    let mut state = schedule(&fresh, change(sec(0)));
    for (poll, next) in [
        (0, 5),
        (119, 124),
        (120, 135),
        (899, 914),
        (900, 960),
        (3_599, 3_659),
        (3_600, 3_900),
        (10_000, 10_300),
    ] {
        state = schedule(&state, polled(sec(poll), false));
        assert!(!state.poll_due(before(sec(next))), "poll at {poll}");
        assert!(state.poll_due(sec(next)), "poll at {poll}");
    }

    let quiet = schedule(&fresh, polled(sec(0), false));
    assert!(!quiet.poll_due(before(sec(300))), "no activity yet is slow");
    assert!(quiet.poll_due(sec(300)));
}

#[test]
fn poll_jitter_is_capped_at_a_tenth_of_the_interval() {
    let state = schedule(&state(), change(sec(0)));
    let small = schedule(
        &state,
        ScheduleEvent::Polled {
            now: sec(0),
            remote_changes: false,
            jitter: ms(300),
        },
    );
    assert!(!small.poll_due(before(ms(5_300))));
    assert!(small.poll_due(ms(5_300)));
    let large = schedule(
        &state,
        ScheduleEvent::Polled {
            now: sec(0),
            remote_changes: false,
            jitter: sec(60),
        },
    );
    assert!(!large.poll_due(before(ms(5_500))));
    assert!(large.poll_due(ms(5_500)));
}

#[test]
fn activity_resets_polling_to_the_fast_tier() {
    let quiet = schedule(&state(), polled(sec(4_000), false));
    assert!(!quiet.poll_due(sec(4_100)), "next poll at 4,300");
    let activities = [
        ("local change", change(sec(4_010))),
        ("explicit request", request(sec(4_010), false)),
        ("first frontend", frontends(sec(4_010), 1)),
        ("remote changes", polled(sec(4_010), true)),
    ];
    for (name, activity) in activities {
        let state = schedule(&quiet, activity);
        assert!(!state.poll_due(before(sec(4_015))), "{name}");
        assert!(state.poll_due(sec(4_015)), "{name}");
        let state = schedule(&state, polled(sec(4_015), false));
        assert!(state.poll_due(sec(4_020)), "{name} keeps the fast tier");
    }

    let open = schedule(&quiet, frontends(sec(4_005), 1));
    let open = schedule(&open, polled(sec(4_200), false));
    assert!(open.poll_due(sec(4_215)), "the 15 s tier");
    for (name, other) in [
        ("second frontend", frontends(sec(4_201), 2)),
        ("overflow", ScheduleEvent::Overflow { now: sec(4_201) }),
        ("unchanged poll", polled(sec(4_201), false)),
    ] {
        let state = schedule(&open, other);
        assert!(!state.poll_due(sec(4_206)), "{name} is not activity");
    }
}

#[test]
fn failures_back_off_from_5_to_300_seconds_and_success_resets() {
    let mut state = apply(state(), &[change(sec(0)), started(sec(3)), failed(sec(4))]);
    assert!(!state.capture_due(before(sec(9))));
    assert!(state.capture_due(sec(9)), "the failed change is kept");
    let mut now = 9;
    for delay in [10, 20, 40, 80, 160, 300, 300] {
        state = apply(state, &[started(sec(now)), failed(sec(now))]);
        assert!(!state.capture_due(before(sec(now + delay))), "{delay}");
        assert!(state.capture_due(sec(now + delay)), "{delay}");
        now += delay;
    }
    state = apply(state, &[started(sec(now)), finished(sec(now))]);
    state = apply(state, &[change(sec(now)), started(sec(now + 3))]);
    let retried = |jitter| {
        schedule(
            &state,
            ScheduleEvent::PassFailed {
                now: sec(now + 3),
                jitter,
            },
        )
    };
    let small = retried(ms(300));
    assert!(!small.capture_due(before(sec(now + 8) + ms(300))));
    assert!(small.capture_due(sec(now + 8) + ms(300)), "success resets");
    let large = retried(sec(999));
    assert!(!large.capture_due(before(sec(now + 8) + ms(500))));
    assert!(
        large.capture_due(sec(now + 8) + ms(500)),
        "jitter is capped at a tenth"
    );
}

#[test]
fn a_configured_first_retry_doubles_to_the_same_ceiling() {
    let timing = Timing {
        retry: ms(10),
        ..Timing::new(sec(3))
    };
    let mut state = apply(
        ScheduleState::new(timing),
        &[change(sec(0)), started(sec(3)), failed(sec(3))],
    );
    let mut now = sec(3);
    for delay in [ms(10), ms(20), ms(40)] {
        assert!(!state.capture_due(before(now + delay)), "{delay:?}");
        assert!(state.capture_due(now + delay), "{delay:?}");
        now += delay;
        state = apply(state, &[started(now), failed(now)]);
    }
    for _ in 0..20 {
        state = apply(state, &[started(now), failed(now)]);
    }
    assert!(!state.capture_due(before(now + sec(300))));
    assert!(state.capture_due(now + sec(300)), "the ceiling stays 300 s");
}

#[test]
fn retry_at_names_the_pending_retry_until_a_pass_succeeds() {
    let state = apply(state(), &[change(sec(0)), started(sec(3))]);
    assert_eq!(state.retry_at(), None);
    let state = apply(state, &[failed(sec(4))]);
    assert_eq!(state.retry_at(), Some(sec(9)));
    let state = apply(state, &[started(sec(9)), finished(sec(10))]);
    assert_eq!(state.retry_at(), None);
}

#[test]
fn a_failed_pass_keeps_its_changes_and_the_ones_made_during_it() {
    let state = apply(
        state(),
        &[
            change(sec(0)),
            started(sec(3)),
            change(sec(5)),
            failed(sec(6)),
        ],
    );
    assert!(!state.capture_due(before(sec(11))));
    assert!(state.capture_due(sec(11)));
    let state = apply(state, &[started(sec(11)), finished(sec(12))]);
    assert!(!state.capture_due(sec(1_000)), "one pass took both");
}

#[test]
fn a_retry_time_delays_capture() {
    let state = apply(state(), &[change(sec(0)), started(sec(3)), failed(sec(10))]);
    let state = schedule(&state, request(sec(11), true));
    assert!(!state.capture_due(sec(11)), "not even a request jumps it");
    assert!(!state.reconcile_due(sec(11)));
    assert!(!state.poll_due(before(sec(15))));
    assert!(state.capture_due(sec(15)));
    assert!(state.reconcile_due(sec(15)));
    assert!(state.poll_due(sec(15)));
}

#[test]
fn reconcile_is_due_at_start_on_overflow_and_hourly_with_a_frontend() {
    let state = schedule(&state(), ScheduleEvent::RunnerStarted { now: sec(0) });
    assert!(state.reconcile_due(sec(0)));
    let state = apply(state, &[reconciling(sec(0)), finished(sec(1))]);
    assert!(!state.reconcile_due(sec(1)));
    assert!(
        !state.reconcile_due(sec(7_200)),
        "not hourly without a frontend"
    );

    let state = schedule(&state, ScheduleEvent::Overflow { now: sec(100) });
    assert!(state.reconcile_due(sec(100)));
    let state = apply(state, &[reconciling(sec(100)), finished(sec(101))]);
    assert!(!state.reconcile_due(sec(101)));

    let state = schedule(&state, frontends(sec(200), 1));
    assert!(!state.reconcile_due(before(sec(3_700))));
    assert!(state.reconcile_due(sec(3_700)));
    let state = apply(state, &[reconciling(sec(3_700)), finished(sec(3_710))]);
    assert!(!state.reconcile_due(before(sec(7_300))));
    assert!(state.reconcile_due(sec(7_300)));
    let closed = schedule(&state, frontends(sec(7_000), 0));
    assert!(!closed.reconcile_due(sec(7_300)));
}

#[test]
fn a_failed_reconcile_is_due_again_after_the_retry() {
    let state = apply(
        state(),
        &[
            ScheduleEvent::Overflow { now: sec(0) },
            reconciling(sec(0)),
            failed(sec(4)),
        ],
    );
    assert!(!state.reconcile_due(before(sec(9))));
    assert!(state.reconcile_due(sec(9)));
    let state = apply(
        state,
        &[reconciling(sec(9)), finished(sec(10)), change(sec(11))],
    );
    let state = apply(state, &[started(sec(14)), failed(sec(15))]);
    assert!(
        !state.reconcile_due(sec(1_000)),
        "a scoped retry must not invent a reconcile"
    );
}

#[test]
fn exit_is_due_only_after_60_idle_seconds_without_a_frontend() {
    let state = schedule(&state(), ScheduleEvent::RunnerStarted { now: sec(0) });
    assert!(!state.exit_due(sec(60)), "the start reconcile is pending");
    let state = apply(state, &[reconciling(sec(0)), finished(sec(1))]);
    let state = schedule(&state, polled(sec(30), false));
    assert!(!state.exit_due(before(sec(61))));
    assert!(state.exit_due(sec(61)), "an unchanged poll is not activity");

    let state = schedule(&state, frontends(sec(61), 1));
    assert!(!state.exit_due(sec(500)));
    let state = schedule(&state, frontends(sec(500), 0));
    assert!(!state.exit_due(before(sec(560))));
    assert!(state.exit_due(sec(560)));

    let pending = schedule(&state, change(sec(561)));
    assert!(!pending.exit_due(sec(1_000)));
    let running = schedule(&pending, started(sec(564)));
    assert!(!running.exit_due(sec(1_000)));
    let done = schedule(&running, finished(sec(1_000)));
    assert!(!done.exit_due(before(sec(1_060))));
    assert!(done.exit_due(sec(1_060)));

    let asked = schedule(&done, request(sec(1_100), false));
    assert!(!asked.exit_due(sec(2_000)));
    let remote = schedule(&done, polled(sec(1_100), true));
    assert!(!remote.exit_due(before(sec(1_160))));
    assert!(remote.exit_due(sec(1_160)));
    let failed = apply(
        done,
        &[change(sec(1_100)), started(sec(1_103)), failed(sec(1_104))],
    );
    assert!(
        !failed.exit_due(sec(5_000)),
        "unpublished changes keep it alive"
    );
}

#[test]
fn an_explicit_reconcile_blocks_exit_until_its_pass_finishes() {
    let state = apply(
        state(),
        &[
            reconciling(sec(0)),
            finished(sec(0)),
            request(sec(50), true),
        ],
    );
    assert!(!state.exit_due(sec(200)));
    let state = schedule(&state, reconciling(sec(200)));
    assert!(!state.exit_due(sec(300)));
    let state = schedule(&state, finished(sec(300)));
    assert!(!state.exit_due(before(sec(360))));
    assert!(state.exit_due(sec(360)));
}

#[test]
fn next_wake_is_the_earliest_deadline() {
    let state = schedule(&state(), ScheduleEvent::RunnerStarted { now: sec(0) });
    assert_eq!(state.next_wake(sec(0)), Duration::ZERO);
    let state = apply(
        state,
        &[reconciling(sec(0)), polled(sec(0), false), finished(sec(1))],
    );
    assert_eq!(
        state.next_wake(sec(1)),
        sec(60),
        "the exit, before the poll"
    );

    let state = schedule(&state, frontends(sec(2), 1));
    assert_eq!(state.next_wake(sec(2)), sec(5), "the fast poll");
    let state = apply(state, &[polled(sec(7), false), change(sec(10))]);
    assert_eq!(state.next_wake(sec(10)), sec(2), "the poll at 12");
    let state = schedule(&state, polled(sec(12), false));
    assert_eq!(state.next_wake(sec(12)), sec(1), "the capture at 13");
    let state = apply(state, &[started(sec(13)), failed(sec(13))]);
    assert_eq!(state.next_wake(sec(13)), sec(5), "the retry at 18");
    assert_eq!(state.next_wake(sec(100)), Duration::ZERO, "overdue");
}

const fn poll_failed(now: Duration) -> ScheduleEvent {
    ScheduleEvent::PollFailed {
        now,
        jitter: Duration::ZERO,
    }
}

#[test]
fn a_failed_poll_backs_off_the_poll_only() {
    let state = apply(
        state(),
        &[
            frontends(sec(0), 1),
            polled(sec(0), false),
            poll_failed(sec(5)),
        ],
    );
    assert!(!state.poll_due(before(sec(10))), "the first retry is 5 s");
    assert!(state.poll_due(sec(10)));
    assert_eq!(state.retry_at(), None, "capture and publish do not wait");

    let asked = schedule(&state, request(sec(6), false));
    assert!(asked.capture_due(sec(6)), "a request is captured at once");
    assert!(
        !asked.poll_due(before(sec(10))),
        "activity does not pull the poll before its retry"
    );

    let again = schedule(&state, poll_failed(sec(10)));
    assert!(!again.poll_due(before(sec(20))), "the retry doubles");
    assert!(again.poll_due(sec(20)));

    let recovered = apply(again, &[polled(sec(20), false), change(sec(21))]);
    assert!(
        recovered.poll_due(sec(26)),
        "a successful poll ends the backoff: activity polls within 5 s"
    );
}
