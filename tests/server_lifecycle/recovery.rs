use brain::server::control::{
    HeartbeatClock, HeartbeatEvent, HeartbeatWorker, RegistrationGate, ServerClient,
};
use brain::server::lifecycle::{ProcessRecord, ServerDecision, ServerGeneration};
use std::sync::{Arc, Barrier, Mutex, mpsc::Receiver};
use std::time::Duration;

use super::support::{
    LiveTui, PROCESS_FIXTURE_PERMITS, RunningServer, prepare_workspace_registry, wait_for,
};

#[test]
fn published_elected_child_is_reaped_for_heartbeat_recovery_with_token_retained() {
    published_elected_child_is_reaped_for_heartbeat_recovery(false);
}

#[test]
fn published_elected_child_is_reaped_for_heartbeat_recovery_with_token_removed() {
    published_elected_child_is_reaped_for_heartbeat_recovery(true);
}

#[test]
fn cleanup_failure_after_publication_keeps_waiter_for_retained_token_recovery() {
    cleanup_failure_after_publication_keeps_waiter_for_recovery(false);
}

#[test]
fn cleanup_failure_after_publication_keeps_waiter_for_removed_token_recovery() {
    cleanup_failure_after_publication_keeps_waiter_for_recovery(true);
}

fn cleanup_failure_after_publication_keeps_waiter_for_recovery(remove_token: bool) {
    let _process_permit = PROCESS_FIXTURE_PERMITS.acquire();
    let home = tempfile::tempdir().expect("temporary server home");
    prepare_workspace_registry(home.path());
    let paths = brain::server::lifecycle::ServerPaths::from_home(home.path());
    let client = brain::server::control::ServerClient::with_launch_context(
        paths.clone(),
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_brain")),
        home.path().to_path_buf(),
    );
    let tui = LiveTui::new(
        home.path(),
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        "91a0cfc2-7427-49d5-a2f1-258f985cd7e5",
        "00000000-0000-0000-0000-000000000032",
    );
    let mut registration = tui.registration(brain::server::lifecycle::ServerGeneration::new());
    let published = Arc::new(Mutex::new(None));
    let error = client
        .connect_and_register_with_gate(
            &mut registration,
            CleanupFailureGate {
                paths: paths.clone(),
                published: Arc::clone(&published),
            },
        )
        .expect_err("injected post-publication cleanup failure must be reported");
    assert!(error.to_string().contains("election"), "{error:#}");
    let (record, token) = published
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .expect("publication hook captured the elected generation");
    std::fs::remove_dir(paths.election_lock()).expect("remove injected token directory");
    if !remove_token {
        std::fs::write(paths.election_lock(), token).expect("restore adopted election token");
    }
    registration.generation = record.generation;
    client
        .register_generation(&registration)
        .expect("register live TUI after reported cleanup failure");

    let status = std::process::Command::new("kill")
        .args(["-KILL", &record.pid.to_string()])
        .status()
        .expect("send SIGKILL");
    assert!(status.success());
    let recovery_boundary = Arc::new(Barrier::new(2));
    let mut worker = HeartbeatWorker::start_with_clock(
        client,
        registration,
        BarrierClock::new(Arc::clone(&recovery_boundary)),
    );
    recovery_boundary.wait();
    let mut recovered = None;
    wait_for("cleanup-failure heartbeat recovery after SIGKILL", || {
        for event in worker.poll() {
            if let HeartbeatEvent::Recovered(generation) = event {
                recovered = Some(generation);
            }
        }
        recovered.is_some()
    });
    assert_ne!(recovered, Some(record.generation));
    worker.shutdown().expect("unregister replacement");
}

fn published_elected_child_is_reaped_for_heartbeat_recovery(remove_token: bool) {
    let _process_permit = PROCESS_FIXTURE_PERMITS.acquire();
    let home = tempfile::tempdir().expect("temporary server home");
    prepare_workspace_registry(home.path());
    let paths = brain::server::lifecycle::ServerPaths::from_home(home.path());
    let client = brain::server::control::ServerClient::with_launch_context(
        paths.clone(),
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_brain")),
        home.path().to_path_buf(),
    );
    let tui = LiveTui::new(
        home.path(),
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        "91a0cfc2-7427-49d5-a2f1-258f985cd7e5",
        "00000000-0000-0000-0000-000000000031",
    );
    let mut registration = tui.registration(brain::server::lifecycle::ServerGeneration::new());
    let published = client
        .connect_and_register(&mut registration)
        .unwrap_or_else(|error| {
            let log = std::fs::read_to_string(paths.log())
                .unwrap_or_else(|read_error| format!("child log unavailable: {read_error}"));
            let retained = std::env::temp_dir().join(format!(
                "brain-server-startup-failure-{}.log", uuid::Uuid::new_v4()
            ));
            std::fs::write(&retained, &log).expect("retain failed child diagnostics");
            panic!("elect and register through production: {error:#}\nchild diagnostics retained at {}:\n{log}", retained.display());
        });
    let status = std::process::Command::new("kill")
        .args(["-KILL", &published.pid.to_string()])
        .status()
        .expect("send SIGKILL");
    assert!(status.success());
    if remove_token {
        std::fs::remove_file(paths.election_lock()).expect("remove adopted election token");
    }
    let recovery_boundary = Arc::new(Barrier::new(2));
    let mut worker = HeartbeatWorker::start_with_clock(
        client,
        registration,
        BarrierClock::new(Arc::clone(&recovery_boundary)),
    );
    recovery_boundary.wait();
    let mut recovered = None;
    wait_for("production heartbeat recovery after SIGKILL", || {
        for event in worker.poll() {
            if let HeartbeatEvent::Recovered(generation) = event {
                recovered = Some(generation);
            }
        }
        recovered.is_some()
    });
    assert_ne!(recovered, Some(published.generation));
    worker.shutdown().expect("unregister replacement");
}

#[test]
fn two_tui_heartbeats_race_recovery_and_share_one_replacement_generation() {
    let mut server = RunningServer::start();
    let family = LiveTui::new(
        server.home(),
        "family",
        "e806258e-491a-436d-9db4-a5ca9903e0d4",
        "57b162df-983a-45c3-ac7e-bad94eb27a99",
        "00000000-0000-0000-0000-000000000011",
    );
    let personal = LiveTui::new(
        server.home(),
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        "91a0cfc2-7427-49d5-a2f1-258f985cd7e5",
        "00000000-0000-0000-0000-000000000012",
    );
    let family_registration = family.registration(server.generation);
    let personal_registration = personal.registration(server.generation);
    server
        .client
        .register_generation(&family_registration)
        .expect("register family");
    server
        .client
        .register_generation(&personal_registration)
        .expect("register personal");
    server.child.kill().expect("crash shared server");
    server.child.wait().expect("reap crashed server");
    let recovery_boundary = Arc::new(Barrier::new(3));
    let mut family_worker = HeartbeatWorker::start_with_clock(
        server.client.clone(),
        family_registration,
        BarrierClock::new(Arc::clone(&recovery_boundary)),
    );
    let mut personal_worker = HeartbeatWorker::start_with_clock(
        server.client.clone(),
        personal_registration,
        BarrierClock::new(Arc::clone(&recovery_boundary)),
    );
    recovery_boundary.wait();
    let mut family_recovered = None;
    let mut personal_recovered = None;
    wait_for("both TUI leases to recover", || {
        for event in family_worker.poll() {
            if let HeartbeatEvent::Recovered(generation) = event {
                family_recovered = Some(generation);
            }
        }
        for event in personal_worker.poll() {
            if let HeartbeatEvent::Recovered(generation) = event {
                personal_recovered = Some(generation);
            }
        }
        family_recovered.is_some() && personal_recovered.is_some()
    });

    assert_eq!(family_recovered, personal_recovered);
    assert_ne!(family_recovered, Some(server.generation));
    let current = family_recovered.unwrap();
    let both_listed = || {
        let (tuis, omitted) = server.client.live_tuis(current).expect("list the TUIs");
        let mut listed: Vec<_> = tuis.iter().map(|tui| tui.tui_id).collect();
        let mut owners = vec![family.owned.id, personal.owned.id];
        listed.sort_unstable_by_key(ToString::to_string);
        owners.sort_unstable_by_key(ToString::to_string);
        assert_eq!((listed, omitted), (owners, false));
    };
    both_listed();
    // Late requests for the old server. The leases have the same IDs in both.
    let (client, old, lease) = (&server.client, server.generation, family.lease_id);
    assert!(client.live_tuis(old).is_err());
    assert!(
        client
            .register_generation(&family.registration(old))
            .is_err()
    );
    assert!(client.heartbeat(old, lease).is_err());
    assert!(client.stop_ingress(old, lease).is_err());
    assert!(client.unregister_generation(old, lease).is_err());
    both_listed();
    family_worker.shutdown().expect("unregister family");
    personal_worker.shutdown().expect("unregister personal");
    wait_for("replacement generation cleanup", || {
        !server.paths.process_record().exists()
            && !server.paths.control_socket().exists()
            && !server.paths.election_lock().exists()
    });
}

#[test]
fn startup_registration_recovers_when_final_unregister_wins_after_connect() {
    let mut server = RunningServer::start();
    let personal = LiveTui::new(
        server.home(),
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        "91a0cfc2-7427-49d5-a2f1-258f985cd7e5",
        "00000000-0000-0000-0000-000000000021",
    );
    let family = LiveTui::new(
        server.home(),
        "family",
        "e806258e-491a-436d-9db4-a5ca9903e0d4",
        "57b162df-983a-45c3-ac7e-bad94eb27a99",
        "00000000-0000-0000-0000-000000000022",
    );
    server
        .client
        .register_generation(&personal.registration(server.generation))
        .expect("register personal");
    let reached = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let gate = FirstConnectGate::new(Arc::clone(&reached), Arc::clone(&release));
    let client = server.client.clone();
    let mut registration = family.registration(server.generation);
    let handshake = std::thread::spawn(move || {
        let record = client
            .connect_and_register_with_gate(&mut registration, gate)
            .expect("recover startup registration");
        (record, registration)
    });
    reached.wait();

    assert_eq!(
        server
            .client
            .unregister_generation(server.generation, personal.lease_id)
            .expect("final unregister"),
        ServerDecision::ShutdownNow
    );
    wait_for("old generation exit before registration", || {
        server.child.try_wait().ok().flatten().is_some()
    });
    release.wait();
    let (replacement, registration) = handshake.join().expect("registration worker");

    assert_ne!(replacement.generation, server.generation);
    assert_eq!(registration.generation, replacement.generation);
    server
        .client
        .unregister_generation(replacement.generation, family.lease_id)
        .expect("unregister family replacement");
    wait_for("replacement generation cleanup", || {
        !server.paths.process_record().exists()
            && !server.paths.control_socket().exists()
            && !server.paths.election_lock().exists()
    });
}

struct BarrierClock {
    recovery_boundary: Arc<Barrier>,
    ticked: bool,
}

impl BarrierClock {
    fn new(recovery_boundary: Arc<Barrier>) -> Self {
        Self {
            recovery_boundary,
            ticked: false,
        }
    }
}

impl HeartbeatClock for BarrierClock {
    fn wait_for_tick(&mut self, _stop: &Receiver<()>) -> bool {
        if self.ticked {
            return false;
        }
        self.ticked = true;
        true
    }

    fn recovery_boundary(&mut self) {
        self.recovery_boundary.wait();
    }
}

struct FirstConnectGate {
    reached: Arc<Barrier>,
    release: Arc<Barrier>,
    blocked: bool,
}

impl FirstConnectGate {
    fn new(reached: Arc<Barrier>, release: Arc<Barrier>) -> Self {
        Self {
            reached,
            release,
            blocked: false,
        }
    }
}

impl RegistrationGate for FirstConnectGate {
    fn after_connect(&mut self, _record: &ProcessRecord) {
        if self.blocked {
            return;
        }
        self.blocked = true;
        self.reached.wait();
        self.release.wait();
    }
}

struct CleanupFailureGate {
    paths: brain::server::lifecycle::ServerPaths,
    published: PublishedCleanupState,
}

type PublishedCleanupState = Arc<Mutex<Option<(ProcessRecord, Vec<u8>)>>>;

impl RegistrationGate for CleanupFailureGate {
    fn after_publication_before_cleanup(&mut self, record: &ProcessRecord) {
        let token = std::fs::read(self.paths.election_lock()).expect("read adopted election token");
        std::fs::remove_file(self.paths.election_lock()).expect("remove adopted election token");
        std::fs::create_dir(self.paths.election_lock()).expect("inject cleanup read failure");
        *self
            .published
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((record.clone(), token));
    }

    fn after_connect(&mut self, _record: &ProcessRecord) {}
}

/// Ticks when told, and reports every step.
struct StepClock {
    tick: Receiver<()>,
    waiting: std::sync::mpsc::Sender<()>,
    recovering: std::sync::mpsc::Sender<()>,
    recover: Receiver<()>,
}

impl HeartbeatClock for StepClock {
    fn wait_for_tick(&mut self, _stop: &Receiver<()>) -> bool {
        let _ = self.waiting.send(());
        self.tick.recv().is_ok()
    }

    fn recovery_boundary(&mut self) {
        let _ = self.recovering.send(());
        let _ = self.recover.recv();
    }
}

/// The senders come before the worker: a failed test drops them first, and the
/// worker it then waits for ends.
struct Stepped {
    tick: std::sync::mpsc::Sender<()>,
    recover: std::sync::mpsc::Sender<()>,
    worker: HeartbeatWorker,
    waiting: Receiver<()>,
    recovering: Receiver<()>,
    family: LiveTui,
    server: RunningServer,
}

const STEP: Duration = Duration::from_secs(10);

/// For a test that allows only one recovery, on a computer that is very busy.
const ONE_RECOVERY: Duration = Duration::from_secs(60);

impl Stepped {
    /// Let the worker recover. One attempt has 4 seconds, so a busy computer may
    /// need more than one.
    fn recover_server(&self) -> ServerGeneration {
        for _ in 0..5 {
            self.recover.send(()).unwrap();
            self.waiting.recv_timeout(STEP).unwrap();
            match self.worker.poll().last() {
                Some(HeartbeatEvent::Recovered(generation)) => return generation,
                Some(HeartbeatEvent::RecoveryFailed(_)) => {
                    assert!(!self.worker.registered());
                    self.tick.send(()).unwrap();
                    self.recovering.recv_timeout(STEP).unwrap();
                }
                None => panic!("a recovery reports how it ended"),
            }
        }
        panic!("the server was not recovered in five attempts");
    }

    /// Whether the server gives this TUI new messages.
    fn accepting(&self, generation: ServerGeneration) -> bool {
        let (tuis, _) = self.server.client.live_tuis(generation).unwrap();
        tuis.iter()
            .find(|tui| tui.tui_id == self.family.owned.id)
            .unwrap()
            .accepting
    }
}

fn stepped() -> Stepped {
    stepped_with(|client| client)
}

fn stepped_with(client: impl FnOnce(ServerClient) -> ServerClient) -> Stepped {
    let server = RunningServer::start();
    let family = LiveTui::new(
        server.home(),
        "family",
        "e806258e-491a-436d-9db4-a5ca9903e0d4",
        "57b162df-983a-45c3-ac7e-bad94eb27a99",
        "00000000-0000-0000-0000-000000000041",
    );
    let registration = family.registration(server.generation);
    server.client.register_generation(&registration).unwrap();
    let (tick, tick_rx) = std::sync::mpsc::channel();
    let (waiting_tx, waiting) = std::sync::mpsc::channel();
    let (recovering_tx, recovering) = std::sync::mpsc::channel();
    let (recover, recover_rx) = std::sync::mpsc::channel();
    let worker = HeartbeatWorker::start_with_clock(
        client(server.client.clone()),
        registration,
        StepClock {
            tick: tick_rx,
            waiting: waiting_tx,
            recovering: recovering_tx,
            recover: recover_rx,
        },
    );
    waiting.recv_timeout(STEP).unwrap();
    Stepped {
        tick,
        recover,
        worker,
        waiting,
        recovering,
        family,
        server,
    }
}

#[test]
fn a_tui_counts_as_registered_only_while_the_server_has_it() {
    let mut stepped = stepped();
    assert!(stepped.worker.registered());
    stepped.server.child.kill().unwrap();
    stepped.server.child.wait().unwrap();
    stepped.tick.send(()).unwrap();
    stepped.recovering.recv_timeout(STEP).unwrap();
    assert!(!stepped.worker.registered());
    stepped.recover_server();
    assert!(stepped.worker.registered());
    drop(stepped.tick);
    stepped.worker.shutdown().unwrap();
}

#[test]
fn a_quitting_tui_takes_no_messages_and_never_starts_another_server() {
    let mut stepped = stepped();
    stepped.worker.stop_ingress().unwrap();
    assert!(!stepped.accepting(stepped.server.generation));

    stepped.server.child.kill().unwrap();
    stepped.server.child.wait().unwrap();
    drop(stepped.recover);
    stepped.tick.send(()).unwrap();
    stepped.waiting.recv_timeout(STEP).unwrap();
    assert!(stepped.recovering.try_recv().is_err());
    assert_eq!(stepped.worker.poll().count(), 0);
    assert!(stepped.server.client.connect_existing().is_err());
    // A missing server is not a reason to wait.
    assert!(stepped.worker.stop_ingress().is_err());
    drop(stepped.tick);
    assert!(stepped.worker.shutdown().is_err());
}

/// The quit finds no server while the worker is already electing a new one.
#[test]
fn a_server_elected_during_a_quit_is_told_to_send_no_messages() {
    let mut stepped = stepped_with(|client| client.with_registration_timeout(ONE_RECOVERY));
    stepped.server.child.kill().unwrap();
    stepped.server.child.wait().unwrap();
    stepped.tick.send(()).unwrap();
    stepped.recovering.recv_timeout(STEP).unwrap();
    assert!(stepped.worker.stop_ingress().is_err());
    stepped.recover.send(()).unwrap();
    stepped.waiting.recv_timeout(ONE_RECOVERY + STEP).unwrap();
    let Some(HeartbeatEvent::Recovered(generation)) = stepped.worker.poll().next() else {
        panic!("the running election finishes");
    };
    assert!(!stepped.accepting(generation));
    drop(stepped.tick);
    stepped.worker.shutdown().unwrap();
}

/// The server runs, but it refuses the first request of the quit.
#[test]
fn a_refused_stop_is_repeated_after_the_next_heartbeat() {
    let mut stepped = stepped();
    let client = stepped.server.client.clone();
    let generation = stepped.server.generation;
    let personal = LiveTui::new(
        stepped.server.home(),
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        "91a0cfc2-7427-49d5-a2f1-258f985cd7e5",
        "00000000-0000-0000-0000-000000000042",
    );
    // The second TUI keeps the server running while the first has no lease.
    let kept = personal.registration(generation);
    client.register_generation(&kept).unwrap();
    let family = stepped.family.registration(generation);
    client
        .unregister_generation(generation, family.lease_id)
        .unwrap();
    assert!(stepped.worker.stop_ingress().is_err());
    client.register_generation(&family).unwrap();
    assert!(stepped.accepting(generation));

    stepped.tick.send(()).unwrap();
    stepped.waiting.recv_timeout(STEP).unwrap();

    assert!(!stepped.accepting(generation));
    drop(stepped.tick);
    stepped.worker.shutdown().unwrap();
}
