use super::{fixture_receiver_violations, rust_fixture};

const PREPARING: &str = "crate::tui::App::poll_preparing_recovery_run";

fn production_source(relative: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(path).expect("read recovery issuance source")
}

fn fixture(preparing: &str, issued: &str, spawn_body: &str) -> tempfile::TempDir {
    let controller = format!(
        "pub struct AgentController;
         pub mod preparation {{ pub struct PreparedLaunch; }}
         pub mod issued;
         impl AgentController {{
             pub fn spawn_prepared(&mut self, prepared: preparation::PreparedLaunch) {{
                 {spawn_body}
             }}
         }}"
    );
    rust_fixture(&[
        ("lib.rs", "mod agent; mod tui;"),
        (
            "agent.rs",
            "pub mod controller;
             pub use controller::AgentController;
             pub use controller::preparation::PreparedLaunch;
             pub use controller::issued::{IssuedSpawn, IssuedBinding};",
        ),
        ("agent/controller.rs", &controller),
        ("agent/controller/issued.rs", issued),
        (
            "tui.rs",
            "pub struct App;
             pub mod receiver {
                 pub struct PreparedReceiverController {
                     pub controller: crate::agent::AgentController,
                     pub prepared: crate::agent::PreparedLaunch,
                 }
             }
             pub mod app_brain {
                 pub mod receiver { pub mod recovery_launch { pub mod preparing; } }
             }",
        ),
        (
            "tui/app_brain/receiver/recovery_launch/preparing.rs",
            preparing,
        ),
    ])
}

fn issue_body(body: &str) -> String {
    format!(
        "use super::{{AgentController, preparation::PreparedLaunch}};
         pub struct IssuedSpawn;
         pub struct IssuedBinding;
         impl AgentController {{
             pub fn issue_spawn(self, prepared: PreparedLaunch) -> (IssuedSpawn, IssuedBinding) {{
                 {body}
             }}
         }}"
    )
}

fn assert_violation(fixture: &tempfile::TempDir, expected: &str) {
    let (target, _) = expected.split_once(": ").expect("exact violating function");
    assert!(
        super::analysis::reachable_from(fixture.path(), PREPARING).contains(target),
        "recovery preparing lost the exact call path to {target}"
    );
    let violations = fixture_receiver_violations(fixture.path());
    assert!(
        violations.iter().any(|violation| violation == expected),
        "recovery issued launch lost its exact audited path to {expected}: {violations:?}"
    );
}

#[test]
fn production_preparing_reaches_the_exact_recovery_issuance_and_worker_path() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let reachable = super::analysis::reachable_from(root, PREPARING);
    for target in [
        "crate::tui::app_brain::receiver::recovery_launch::preparing::issue_recovery_spawn",
        "crate::agent::controller::AgentController::issue_spawn",
        "crate::agent::controller::issued::spawn_issued",
        "crate::agent::controller::AgentController::spawn_prepared",
        "crate::agent::controller::preparation::Preparation::spawn",
    ] {
        assert!(
            reachable.contains(target),
            "recovery preparing lost {target}"
        );
    }
}

#[test]
fn an_uncalled_receiver_forwarder_cannot_supply_the_preparing_edge() {
    let preparing = format!(
        "impl crate::tui::App {{ pub fn poll_preparing_recovery_run(&mut self) {{}} }}
         fn issue_recovery_spawn({PARAMETERS}) {{ controller.issue_spawn(prepared); }}"
    );
    let fixture = fixture(&preparing, &issue_body(""), "");
    let reachable = super::analysis::reachable_from(fixture.path(), PREPARING);
    assert!(!reachable.contains("crate::agent::controller::AgentController::issue_spawn"));
}

#[test]
fn recovery_preparation_keeps_issue_spawn_and_its_closure_body_reachable() {
    let preparing = production_source("src/tui/app_brain/receiver/recovery_launch/preparing.rs");
    for body in [
        "self.submit_now();",
        "std::thread::Builder::new().spawn(move || { self.submit_now(); });",
    ] {
        let fixture = fixture(&preparing, &issue_body(body), "");
        assert_violation(
            &fixture,
            "crate::agent::controller::AgentController::issue_spawn: interactive AgentController submit_now",
        );
    }
}

#[test]
fn recovery_production_worker_keeps_spawn_prepared_body_reachable() {
    let preparing = production_source("src/tui/app_brain/receiver/recovery_launch/preparing.rs");
    let issued = production_source("src/agent/controller/issued.rs");
    for (body, expected) in [
        (
            "self.submit_now();",
            "interactive AgentController submit_now",
        ),
        (
            "std::thread::sleep(std::time::Duration::ZERO);",
            "blocking activity wait",
        ),
    ] {
        let fixture = fixture(&preparing, &issued, body);
        assert_violation(
            &fixture,
            &format!("crate::agent::controller::AgentController::spawn_prepared: {expected}"),
        );
    }
}

#[test]
fn recovery_production_issuance_with_benign_worker_remains_available() {
    let preparing = production_source("src/tui/app_brain/receiver/recovery_launch/preparing.rs");
    for issued in [
        issue_body(""),
        production_source("src/agent/controller/issued.rs"),
    ] {
        let fixture = fixture(&preparing, &issued, "");
        assert_eq!(
            fixture_receiver_violations(fixture.path()),
            Vec::<String>::new()
        );
    }
}

fn boundary_violations(name: &str, parameters: &str, body: &str) -> Vec<String> {
    let preparing = format!("pub fn {name}({parameters}) {{ {body} }}");
    let fixture = fixture(&preparing, &issue_body(""), "");
    fixture_receiver_violations(fixture.path())
}

const PARAMETERS: &str =
    "controller: crate::agent::AgentController, prepared: crate::agent::PreparedLaunch";

#[test]
fn only_the_exact_typed_recovery_forwarder_classifies_issue_spawn() {
    assert_eq!(
        boundary_violations(
            "issue_recovery_spawn",
            PARAMETERS,
            "controller.issue_spawn(prepared);"
        ),
        Vec::<String>::new(),
    );
    for (name, parameters, body) in [
        ("dispatch", PARAMETERS, "controller.issue_spawn(prepared);"),
        (
            "issue_recovery_spawn",
            PARAMETERS,
            "controller.issue_spawn();",
        ),
        (
            "issue_recovery_spawn",
            PARAMETERS,
            "controller.issue_spawn(prepared, prepared);",
        ),
        (
            "issue_recovery_spawn",
            PARAMETERS,
            "controller.issue_spawn(&prepared);",
        ),
        (
            "issue_recovery_spawn",
            PARAMETERS,
            "controller.issue_spawn::<()>(prepared);",
        ),
        (
            "issue_recovery_spawn",
            PARAMETERS,
            "crate::agent::AgentController::issue_spawn(controller, prepared);",
        ),
        (
            "issue_recovery_spawn",
            PARAMETERS,
            "controller.issue_other(prepared);",
        ),
        (
            "issue_recovery_spawn",
            "other: crate::agent::AgentController, prepared: crate::agent::PreparedLaunch",
            "other.issue_spawn(prepared);",
        ),
        (
            "issue_recovery_spawn",
            "controller: &crate::agent::AgentController, prepared: crate::agent::PreparedLaunch",
            "controller.issue_spawn(prepared);",
        ),
        (
            "issue_recovery_spawn",
            "controller: crate::agent::AgentController, prepared: &crate::agent::PreparedLaunch",
            "controller.issue_spawn(prepared);",
        ),
        (
            "issue_recovery_spawn",
            "controller: crate::agent::AgentController, prepared: crate::tui::receiver::PreparedReceiverController",
            "controller.issue_spawn(prepared);",
        ),
    ] {
        let violations = boundary_violations(name, parameters, body);
        assert!(
            violations
                .iter()
                .any(|v| v.contains("unclassified AgentController operation")),
            "misrouted or changed recovery issuance escaped classification: {name}({parameters}) {{ {body} }}: {violations:?}"
        );
    }
}
