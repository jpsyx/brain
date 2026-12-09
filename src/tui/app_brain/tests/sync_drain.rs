//! Leaving an engine drains it first (M7.6 B2): the next engine starts only
//! once the outgoing one no longer syncs the tree, and nothing waits
//! meanwhile. With a fake engine, a fake binding source and the injected
//! clock.

use brain_sync::client::RequestKind;

use super::receiver_sync::configure_receiver_sync;
use super::sync_support::{accept, following_app, idle_status, launched, poll, running_status};
use crate::tui::action::GlobalAction;
use crate::tui::modal_state::FlashKind;
use crate::tui::sync_engine::{LegacyRequest, Outgoing, Routing, SyncMode};

const RUNNER_NOTICE: &str = "waiting for the new engine's runner to stop";
const LEGACY_NOTICE: &str = "waiting for the legacy sync to finish";

#[test]
fn engine_to_legacy_drains_first() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(running_status());

    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);

    assert_eq!(engine.released(), 1, "the lease is dropped");
    assert_eq!(engine.stops(), 1, "one stop request");
    assert_eq!(
        app.take_legacy_request(),
        None,
        "nothing legacy while the runner lives"
    );
    assert_eq!(
        app.status.sync_status(),
        Some(format!("↻ {RUNNER_NOTICE}")).as_deref()
    );
    app.execute_global_action(GlobalAction::SyncBrainNow);
    assert!(matches!(
        app.status.flash(),
        Some(FlashKind::Info(text)) if text == RUNNER_NOTICE
    ));
    assert_eq!(
        engine.kinds(),
        [RequestKind::Discover],
        "no request while draining"
    );

    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), None, "still draining");
    assert_eq!(engine.stops(), 1, "asked once");

    engine.set_status(idle_status());
    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert_eq!(
        app.services.sync_routing(),
        Routing::Steady(SyncMode::Legacy)
    );
}

/// Engine to Off drains too, so a pin that follows at once still waits for
/// the runner (M7.6 review M1).
#[test]
fn engine_to_off_drains_so_a_later_pin_waits_for_the_runner() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    let mut status = running_status();
    status.conflicts = 2;
    engine.set_status(status);
    poll(&mut app, &clock);
    assert!(
        app.status.persistent_warning().is_some(),
        "the engine's warning shows"
    );

    source.answer(SyncMode::Off);
    poll(&mut app, &clock);

    assert_eq!(engine.released(), 1);
    assert_eq!(engine.stops(), 1);
    assert_eq!(
        app.services.sync_routing(),
        Routing::Draining {
            outgoing: Outgoing::Engine,
            then: SyncMode::Off
        }
    );
    assert!(
        app.status.persistent_warning().is_none(),
        "D16: the engine's warning goes"
    );

    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), None, "the runner still lives");

    engine.set_status(idle_status());
    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert_eq!(engine.stops(), 1);
}

/// Back to the engine while its old runner stops: the lease and the check
/// wait for that runner to go, so the check starts a fresh one and the
/// lease never sits with no runner (M7.6 review M2).
#[test]
fn a_return_to_the_engine_waits_for_the_old_runner_then_starts_a_new_one() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(running_status());
    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);

    assert_eq!(engine.holds(), 1, "no new lease while the old runner stops");
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert_eq!(
        app.services.sync_routing(),
        Routing::Draining {
            outgoing: Outgoing::Engine,
            then: SyncMode::Engine
        }
    );

    engine.set_status(idle_status());
    poll(&mut app, &clock);

    assert_eq!(
        app.services.sync_routing(),
        Routing::Steady(SyncMode::Engine)
    );
    assert_eq!(engine.holds(), 2);
    assert_eq!(
        engine.kinds(),
        [RequestKind::Discover, RequestKind::Discover],
        "the check starts a fresh runner"
    );
    assert_eq!(app.take_legacy_request(), None);
}

/// Legacy to Engine waits for a legacy sync the shell may still run: the
/// runner starts only once no legacy sync is live (M7.6 review I2).
#[test]
fn legacy_to_engine_waits_for_the_legacy_sync() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Legacy);
    app.start_sync_routing();
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    clock.set_live(Some("pull"));

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Stop));
    poll(&mut app, &clock);

    assert_eq!(engine.holds(), 0, "no runner beside the legacy sync");
    assert_eq!(engine.kinds().len(), 0);
    assert_eq!(
        app.status.sync_status(),
        Some(format!("↻ {LEGACY_NOTICE}")).as_deref()
    );
    app.execute_global_action(GlobalAction::SyncBrainNow);
    assert!(matches!(
        app.status.flash(),
        Some(FlashKind::Info(text)) if text == LEGACY_NOTICE
    ));

    clock.set_live(None);
    poll(&mut app, &clock);

    assert_eq!(
        app.services.sync_routing(),
        Routing::Steady(SyncMode::Engine)
    );
    assert_eq!(engine.holds(), 1);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
}

/// A status that cannot be read keeps the drain waiting: the legacy
/// services never start on a guess while the runner may live.
#[test]
fn an_unreadable_status_keeps_the_drain_waiting() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(running_status());
    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);
    engine.lose_status();

    poll(&mut app, &clock);

    assert_eq!(app.take_legacy_request(), None);
    assert_eq!(
        app.services.sync_routing(),
        Routing::Draining {
            outgoing: Outgoing::Engine,
            then: SyncMode::Legacy
        }
    );
}

/// What a drain's event loop saw, sent back from its thread.
struct DrainOutcome {
    stops: usize,
    holds: usize,
    kinds: Vec<RequestKind>,
    /// The most status reads any one sync poll made.
    reads_per_poll: usize,
    routing: Routing,
    footer: Option<String>,
    launched: Vec<crate::state::ReceiverJobId>,
    accepted: crate::state::ReceiverJobId,
    legacy_requests: usize,
    legacy_pulls: usize,
}

const POLLS: usize = 20;

/// Leaves the `outgoing` engine, which never stops syncing, then runs every
/// stage the event loop runs each tick `POLLS` times.
fn drain_forever(outgoing: Outgoing) -> DrainOutcome {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    app.receiver.record_intent(true);
    configure_receiver_sync(&app);
    let (from, to) = match outgoing {
        Outgoing::Engine => (SyncMode::Engine, SyncMode::Legacy),
        Outgoing::Legacy => (SyncMode::Legacy, SyncMode::Engine),
    };
    source.answer(from);
    app.start_sync_routing();
    engine.set_status(running_status());
    clock.set_live(Some("pull"));
    source.answer(to);
    poll(&mut app, &clock);
    let _ = app.take_legacy_request();
    let (_db, accepted, _transport) = accept(&mut app, "start during the drain");

    let mut reads_per_poll = 0;
    let mut legacy_requests = 0;
    for _ in 0..POLLS {
        app.tick_receiver();
        let before = engine.status_reads();
        poll(&mut app, &clock);
        reads_per_poll = reads_per_poll.max(engine.status_reads() - before);
        app.tick_triage_gate();
        app.execute_global_action(GlobalAction::SyncBrainNow);
        legacy_requests += usize::from(app.take_legacy_request().is_some());
    }
    DrainOutcome {
        stops: engine.stops(),
        holds: engine.holds(),
        kinds: engine.kinds(),
        reads_per_poll,
        routing: app.services.sync_routing(),
        footer: app.status.sync_status().map(str::to_owned),
        launched: launched(&app),
        accepted: accepted.job_id(),
        legacy_requests,
        legacy_pulls: clock.launches().len(),
    }
}

/// Design 4.12 and spec 3.2 "While draining": nothing waits for the
/// outgoing engine. With one that never stops, in both directions, every
/// stage the event loop runs each tick returns, the drain reads the status
/// at most once per poll, a receiver message starts at once, "Sync brain
/// now" answers, and the next engine never starts. The loop runs on its own
/// thread under a liveness bound, so a drain that waited fails by name.
#[test]
fn the_event_loop_waits_for_nothing_while_an_engine_drains() {
    const LIVENESS: std::time::Duration = std::time::Duration::from_secs(30);
    for outgoing in [Outgoing::Engine, Outgoing::Legacy] {
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _ = sender.send(drain_forever(outgoing));
        });
        let outcome = match receiver.recv_timeout(LIVENESS) {
            Ok(outcome) => outcome,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                panic!("the event loop waited for the draining {outgoing:?}")
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                std::panic::resume_unwind(worker.join().unwrap_err())
            }
        };

        let (then, notice, stops, kinds) = match outgoing {
            Outgoing::Engine => (
                SyncMode::Legacy,
                RUNNER_NOTICE,
                1,
                vec![RequestKind::Discover],
            ),
            Outgoing::Legacy => (SyncMode::Engine, LEGACY_NOTICE, 0, Vec::new()),
        };
        assert_eq!(outcome.stops, stops, "{outgoing:?}: asked once at most");
        assert_eq!(
            outcome.holds, stops,
            "{outgoing:?}: no lease taken while draining"
        );
        assert_eq!(
            outcome.kinds, kinds,
            "{outgoing:?}: no request while draining"
        );
        assert!(
            outcome.reads_per_poll <= 1,
            "{outgoing:?}: {} reads in one poll",
            outcome.reads_per_poll
        );
        assert_eq!(outcome.routing, Routing::Draining { outgoing, then });
        assert_eq!(outcome.footer, Some(format!("↻ {notice}")), "{outgoing:?}");
        assert_eq!(
            outcome.launched,
            [outcome.accepted],
            "{outgoing:?}: the message started at once"
        );
        assert_eq!(
            outcome.legacy_requests, 0,
            "{outgoing:?}: no legacy service"
        );
        assert_eq!(outcome.legacy_pulls, 0, "{outgoing:?}: no legacy pull");
    }
}
