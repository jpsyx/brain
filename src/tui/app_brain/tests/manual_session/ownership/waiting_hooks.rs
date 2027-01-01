//! The hooks of several tabs wait for the machine record beside an idle receiver.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::*;

/// How long another process keeps the machine record busy.
const BUSY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Start,
    Stop,
}

struct SetOnDrop<'a>(&'a AtomicBool);

impl Drop for SetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// What the interface met while the machine record was busy.
#[derive(Debug)]
struct Busy {
    /// The slowest receiver tick and next key.
    slowest: Duration,
    /// The share of probes that found the workspace writer taken.
    taken: f64,
}

struct Tab {
    spec: LaunchSpec,
    session: String,
}

struct Fixture {
    temporary: tempfile::TempDir,
    app: App,
    mine: crate::ownership::handle::Ownership,
    kind: AgentKind,
    tabs: Vec<Tab>,
}

impl Fixture {
    /// An idle enabled receiver beside `count` manual tabs.
    fn with_tabs(kind: AgentKind, count: usize) -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_claimable_launches(&temporary, kind);
        app.receiver.record_intent(true);
        let tabs = (0..count)
            .map(|tab| {
                let recording = TransportRecording::default();
                app.brain.replace_manual_transport(recording.transport());
                app.start_manual_session(name(&format!("Tab {tab}")));
                Tab {
                    spec: recording.launch_specs().remove(0),
                    session: uuid::Uuid::new_v4().to_string(),
                }
            })
            .collect();
        app.tick_receiver();
        next_search_key(&mut app);
        Self {
            temporary,
            app,
            mine,
            kind,
            tabs,
        }
    }

    fn start(&self, tab: &Tab) -> LaunchHook {
        LaunchHook::start(&tab.spec, self.kind, &tab.session)
    }

    /// Run `event` in every tab and measure the interface until the record frees.
    fn while_the_record_is_busy(&mut self, event: Event) -> Busy {
        if event == Event::Stop {
            // Only a registered conversation can publish its answer.
            for tab in &self.tabs {
                self.start(tab).finish();
            }
        }
        let record = record_writer(&self.mine);
        let mut hooks: Vec<_> = self
            .tabs
            .iter()
            .map(|tab| match event {
                Event::Start => self.start(tab),
                Event::Stop => LaunchHook::stop(&tab.spec, self.kind, &tab.session, "the answer"),
            })
            .collect();
        // A hook keeps its turn until the record answers it. One that has it
        // here and after the measurement waited all the way through.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !hooks.iter_mut().all(LaunchHook::has_its_turn) {
            assert!(Instant::now() < deadline, "a hook never began to wait");
            std::thread::sleep(Duration::from_millis(1));
        }

        let (slowest, taken) = self.measure();

        assert!(
            hooks.iter_mut().all(LaunchHook::has_its_turn),
            "a hook ended while the record was still busy: {slowest:?}, {taken}"
        );
        drop(record);
        hooks.into_iter().for_each(LaunchHook::finish);
        Busy { slowest, taken }
    }

    fn measure(&mut self) -> (Duration, f64) {
        let probe = rusqlite::Connection::open(self.app.context.state_db_path()).unwrap();
        probe.busy_timeout(Duration::ZERO).unwrap();
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let done = &done;
            // Also on a panic, or the scope would wait for the probe forever.
            let stop_probing = SetOnDrop(done);
            let probes = scope.spawn(move || {
                let (mut taken, mut probes) = (0.0, 0.0);
                while !done.load(Ordering::Relaxed) {
                    probes += 1.0;
                    if probe.execute_batch("BEGIN IMMEDIATE; ROLLBACK").is_err() {
                        taken += 1.0;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                taken / probes
            });
            let (began, mut slowest) = (Instant::now(), Duration::ZERO);
            while began.elapsed() < BUSY {
                let tick = Instant::now();
                self.app.tick_receiver();
                next_search_key(&mut self.app);
                slowest = slowest.max(tick.elapsed());
                std::thread::sleep(Duration::from_millis(5));
            }
            drop(stop_probing);
            (slowest, probes.join().unwrap())
        })
    }

    /// Every tab ended as it would have with the record free. A hook that ran out
    /// of time leaves its conversation unbound or its answer unpublished.
    fn assert_normal_outcomes(&self, event: Event) {
        let state = rusqlite::Connection::open(self.app.context.state_db_path()).unwrap();
        let bound: Vec<_> = owned_launches(&self.temporary)
            .into_iter()
            .filter_map(|launch| launch.native_id)
            .collect();
        for tab in &self.tabs {
            let case = format!("{:?}, {event:?}", self.kind);
            let status: String = state
                .query_row(
                    "SELECT completion_status FROM brain_sessions
                     WHERE agent_session_id = ?1 AND locked_pid IS NOT NULL",
                    [&tab.session],
                    |row| row.get(0),
                )
                .unwrap();
            let lifecycle = Path::new(environment_value(&tab.spec, "BRAIN_LIFECYCLE_DIR"));
            assert!(bound.contains(&tab.session), "{case}: not bound");
            assert!(
                !lifecycle.join("binding-refused.json").exists(),
                "{case}: refused"
            );
            if event == Event::Start {
                assert_eq!(status, "active", "{case}");
                continue;
            }
            assert_eq!(status, "completed", "{case}");
            let answer = Path::new(environment_value(&tab.spec, "BRAIN_RESPONSE_DIR")).join(
                format!("{}.json", environment_value(&tab.spec, "BRAIN_RESPONSE_ID")),
            );
            let answer = std::fs::read_to_string(answer).unwrap();
            assert!(answer.contains("the answer"), "{case}: {answer}");
        }
    }
}

fn busy(kind: AgentKind, event: Event, tabs: usize) -> Busy {
    let mut fixture = Fixture::with_tabs(kind, tabs);
    let busy = fixture.while_the_record_is_busy(event);
    fixture.assert_normal_outcomes(event);
    assert!(fixture.app.shutdown_agent_controllers().is_empty());
    assert!(fixture.mine.leave().unwrap().is_empty());
    busy
}

/// More waiting hooks must not take more of the workspace writer. The bounds lie
/// between four hooks that wait without it and four that share out its gaps.
fn assert_responsive(event: Event, tabs: usize) {
    let met = AgentKind::ALL.map(|kind| (kind, busy(kind, event, tabs)));
    assert!(
        met.iter()
            .all(|(_, busy)| busy.taken < 0.35 && busy.slowest < Duration::from_millis(500)),
        "{tabs} waiting {event:?} hooks: {met:#?}"
    );
}

#[test]
fn an_idle_receiver_is_responsive_while_the_record_is_busy() {
    assert_responsive(Event::Stop, 0);
}

#[test]
fn an_idle_receiver_is_responsive_beside_one_waiting_stop() {
    assert_responsive(Event::Stop, 1);
}

#[test]
fn an_idle_receiver_is_responsive_beside_waiting_stops_of_several_tabs() {
    assert_responsive(Event::Stop, 4);
}

#[test]
fn an_idle_receiver_is_responsive_beside_waiting_starts_of_several_tabs() {
    assert_responsive(Event::Start, 4);
}
