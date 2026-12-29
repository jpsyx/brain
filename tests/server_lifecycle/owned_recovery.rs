use super::support::{LiveTui, RunningServer};
use brain::server::control::{HeartbeatClock, HeartbeatWorker};
use std::sync::mpsc::Receiver;

/// Ticks twice for a TUI that may not register.
struct ForbiddenClock(u8);

impl HeartbeatClock for ForbiddenClock {
    fn wait_for_tick(&mut self, _stop: &Receiver<()>) -> bool {
        self.0 += 1;
        self.0 <= 2
    }

    fn may_register(&self) -> bool {
        false
    }

    fn recovery_boundary(&mut self) {
        panic!("it may not look for a server");
    }
}

#[test]
fn a_tui_that_may_not_register_never_starts_another_server() {
    let mut server = RunningServer::start();
    let family = LiveTui::new(
        server.home(),
        "family",
        "e806258e-491a-436d-9db4-a5ca9903e0d4",
        "57b162df-983a-45c3-ac7e-bad94eb27a99",
        "00000000-0000-0000-0000-000000000051",
    );
    let registration = family.registration(server.generation);
    server.client.register_generation(&registration).unwrap();
    server.child.kill().unwrap();
    server.child.wait().unwrap();
    let mut worker =
        HeartbeatWorker::start_with_clock(server.client.clone(), registration, ForbiddenClock(0));
    // `shutdown` first waits for the two ticks. A panic would be another error.
    let error = worker.shutdown().unwrap_err();
    assert!(
        format!("{error:#}").contains("unregistering the TUI lease"),
        "{error:#}"
    );
    assert_eq!(worker.poll().count(), 0);
    assert!(server.client.connect_existing().is_err());
}
