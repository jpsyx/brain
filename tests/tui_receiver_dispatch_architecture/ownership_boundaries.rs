use super::{fixture_receiver_violations, rust_fixture};

fn stop_violations(dispatch: &str, mode: bool, extra: &str) -> Vec<String> {
    let receiver = format!(
        "pub fn cleanup(controller: &mut crate::agent::controller::AgentController) {{ {dispatch} }}"
    );
    let controller = format!(
        "pub struct AgentController;
         impl AgentController {{
             pub fn shutdown(&mut self) {{ self.shutdown_with(false); }}
             pub fn shutdown_interactive(&mut self) {{ self.shutdown_with({mode}); }}
             fn shutdown_with(&mut self, immediate: bool) {{ {extra} }}
         }}"
    );
    let fixture = rust_fixture(&[
        ("lib.rs", "mod receiver; mod agent { pub mod controller; }"),
        ("receiver.rs", &receiver),
        ("agent/controller.rs", &controller),
    ]);
    fixture_receiver_violations(fixture.path())
}

#[test]
fn shutdown_wrappers_select_their_own_mode_and_keep_their_bodies_audited() {
    let calls = "controller.shutdown_interactive(); controller.shutdown();";
    assert_eq!(stop_violations(calls, true, ""), Vec::<String>::new());
    for violations in [
        stop_violations(calls, false, ""),
        stop_violations("controller.shutdown_with(true);", true, ""),
        stop_violations("controller.shutdown_interactive(false);", true, ""),
        stop_violations("controller.shutdown_other();", true, ""),
    ] {
        assert!(
            violations
                .iter()
                .any(|v| v.contains("unclassified AgentController")),
            "raw, misdirected or unknown stop escaped the guard: {violations:?}"
        );
    }
    let violations = stop_violations(
        "controller.shutdown_interactive();",
        true,
        "self.submit_now();",
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("AgentController submit_now")),
        "{violations:?}"
    );
}

fn stop_step_violations(dispatch: &str, stop: &str, release: &str, retain: &str) -> Vec<String> {
    let receiver = format!(
        "pub fn cleanup(controller: &mut crate::agent::controller::AgentController) {{ {dispatch} }}"
    );
    let controller = format!(
        "pub struct AgentController;
         impl AgentController {{
             pub fn shutdown_interactive(&mut self) {{ self.shutdown_with(true); }}
             fn shutdown_with(&mut self, immediate: bool) {{
                 {stop}
                 self.release_custody(immediate);
             }}
             fn stop_agent(&mut self, immediate: bool) {{ self.retain_bundle(immediate); }}
             fn release_custody(&mut self, immediate: bool) {{ {release} }}
             fn retain_bundle(&mut self, immediate: bool) {{ {retain} }}
             fn mark_bundle_pending(&mut self) {{}}
         }}"
    );
    let fixture = rust_fixture(&[
        ("lib.rs", "mod receiver; mod agent { pub mod controller; }"),
        ("receiver.rs", &receiver),
        ("agent/controller.rs", &controller),
    ]);
    fixture_receiver_violations(fixture.path())
}

#[test]
fn stop_steps_run_only_in_their_place_and_keep_their_bodies_audited() {
    let call = "controller.shutdown_interactive(); controller.grant_lock_was_busy();";
    let stop = "self.stop_agent(immediate);";
    let release = "self.retain_bundle(immediate);";
    let retain = "self.mark_bundle_pending();";
    assert_eq!(
        stop_step_violations(call, stop, release, retain),
        Vec::<String>::new()
    );
    for (reason, violations) in [
        (
            "a receiver skipped the revocation",
            stop_step_violations("controller.release_custody(true);", stop, release, retain),
        ),
        (
            "a step chose its own mode",
            stop_step_violations(call, "self.stop_agent(false);", release, retain),
        ),
        (
            "a step ran out of its place",
            stop_step_violations(call, stop, "self.stop_agent(immediate);", retain),
        ),
        (
            "an unknown step was accepted",
            stop_step_violations(call, stop, release, "self.other_step(immediate);"),
        ),
    ] {
        assert!(
            violations
                .iter()
                .any(|v| v.contains("unclassified AgentController")),
            "{reason}: {violations:?}"
        );
    }
    let violations = stop_step_violations(call, stop, release, "self.submit_now();");
    assert!(
        violations
            .iter()
            .any(|v| v.contains("AgentController submit_now")),
        "{violations:?}"
    );
}

fn spawn_violations(gate: &str, extra: &str, receiver: &str) -> Vec<String> {
    let spawn = format!(
        "pub struct Preparation;
         impl Preparation {{
            pub fn spawn() {{
                super::ownership::wait_at_test_spawn_gate(std::env::var_os({gate:?}));
                {extra}
            }}
         }}"
    );
    let dispatch = format!(
        "fn dispatch() {{ crate::agent::controller::preparation::Preparation::spawn(); {receiver} }}"
    );
    let fixture = rust_fixture(&[
        (
            "lib.rs",
            "mod receiver; mod agent { pub mod controller { pub mod preparation; pub mod ownership; } }",
        ),
        ("receiver.rs", &dispatch),
        ("agent/controller/preparation.rs", &spawn),
        (
            "agent/controller/ownership.rs",
            "pub fn wait_at_test_spawn_gate(path: Option<std::ffi::OsString>) {
            let Some(path) = path else { return; };
            exchange_at_spawn_gate();
         }
         pub fn exchange_at_spawn_gate() { std::thread::park_timeout(std::time::Duration::ZERO); }",
        ),
    ]);
    fixture_receiver_violations(fixture.path())
}

#[test]
fn only_the_opt_in_spawn_test_may_wait_at_the_gate() {
    let gate = "BRAIN_TEST_SPAWN_GATE";
    assert_eq!(spawn_violations(gate, "", ""), Vec::<String>::new());
    for violations in [
        spawn_violations("BRAIN_ROOT", "", ""),
        spawn_violations(gate, "super::ownership::exchange_at_spawn_gate();", ""),
        spawn_violations(gate, "std::thread::sleep(std::time::Duration::ZERO);", ""),
        spawn_violations(
            gate,
            "",
            r#"crate::agent::controller::ownership::wait_at_test_spawn_gate(std::env::var_os("BRAIN_TEST_SPAWN_GATE"));"#,
        ),
    ] {
        assert!(
            violations
                .iter()
                .any(|v| v.contains("blocking activity wait")),
            "{violations:?}"
        );
    }
}

fn status_violations(caller: &str, parameter: &str, message: &str, extra: &str) -> Vec<String> {
    let status = format!(
        "pub fn {caller}(client: &crate::server::control::client::ServerClient,
                          status: crate::server::control::Snapshot) {{
             client.live_tuis(status.generation);
         }}"
    );
    let client = format!(
        "use crate::server::control::protocol::ControlRequest;
         use crate::server::lifecycle::state::ServerGeneration;
         pub struct ServerClient;
         impl ServerClient {{
             pub fn live_tuis(&self, generation: {parameter}) {{
                 self.request(&ControlRequest::{message} {{ generation }});
                 {extra}
             }}
             pub fn request(&self, message: &ControlRequest) {{
                 let mut stream: std::os::unix::net::UnixStream = todo!();
                 stream.read(&mut [0]);
             }}
         }}"
    );
    let fixture = rust_fixture(&[
        ("lib.rs",
         "mod command { pub mod server { pub mod receiver { pub mod enablement; } } }
          mod server {
              pub mod control {
                  pub mod client;
                  pub mod protocol { pub enum ControlRequest {} }
                  pub struct Snapshot { pub generation: crate::server::lifecycle::state::ServerGeneration }
              }
              pub mod lifecycle { pub mod state { pub struct ServerGeneration; } }
          }"),
        ("command/server/receiver/enablement.rs", &status),
        ("server/control/client.rs", &client),
    ]);
    fixture_receiver_violations(fixture.path())
}

#[test]
fn registration_status_only_authorizes_the_generation_bound_control_request() {
    let status = "status_of";
    let generation = "ServerGeneration";
    let request = "LiveTuis";
    assert_eq!(
        status_violations(status, generation, request, ""),
        Vec::<String>::new()
    );
    for violations in [
        status_violations(status, "std::os::unix::net::UnixStream", request, ""),
        status_violations(status, generation, "TakeJob", ""),
        status_violations(
            status,
            generation,
            request,
            "let mut stream: std::os::unix::net::UnixStream = todo!(); stream.read(&mut [0]);",
        ),
    ] {
        assert!(
            violations.iter().any(|v| v.contains("Unix socket read")),
            "{violations:?}"
        );
    }
    assert!(!status_violations("dispatch", generation, request, "").is_empty());
}
