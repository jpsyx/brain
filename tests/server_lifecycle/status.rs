use std::path::Path;
use std::process::Command;

use brain::agent::AgentKind;
use brain::ownership::handle::LaunchIdentity;
use brain::ownership::model::SessionRole;

use super::support::{LiveTui, RunningServer};

fn status(home: &Path, arguments: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_brain"))
        .args(["server", "status"])
        .args(arguments)
        .env("HOME", home)
        .env("NO_COLOR", "1")
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .expect("run brain server status");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

fn family(home: &Path) -> LiveTui {
    LiveTui::new(
        home,
        "family",
        "e806258e-491a-436d-9db4-a5ca9903e0d4",
        "57b162df-983a-45c3-ac7e-bad94eb27a99",
        "00000000-0000-0000-0000-000000000011",
    )
}

fn personal(home: &Path) -> LiveTui {
    LiveTui::new(
        home,
        "personal",
        "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        "91a0cfc2-7427-49d5-a2f1-258f985cd7e5",
        "00000000-0000-0000-0000-000000000012",
    )
}

#[test]
fn status_names_each_tui_its_sessions_and_its_receiver() {
    let server = RunningServer::start();
    let (family, personal) = (family(server.home()), personal(server.home()));
    let _sms = family
        .owned
        .ownership
        .claim(LaunchIdentity {
            nonce: "0123456789abcdef".to_owned(),
            instance_id: None,
            tab_title: "SMS".to_owned(),
            role: SessionRole::Sms,
            frontend: AgentKind::Codex,
            native_id: Some("0199b3f0-7e11-7d02-9a4b-1c2d3e4f5a6b".to_owned()),
        })
        .expect("claim");
    // Only `family` is registered with the server.
    server
        .client
        .register_generation(&family.registration(server.generation))
        .expect("register family");

    let json: serde_json::Value =
        serde_json::from_str(&status(server.home(), &["--json"])).expect("JSON");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["server"]["state"], "running");
    assert_eq!(json["server"]["pid"], server.child.id());
    let tuis = json["tuis"].as_array().expect("TUIs");
    let shown = |index: usize| {
        let tui: &serde_json::Value = &tuis[index];
        (
            tui["workspace"].as_str().unwrap(),
            tui["tui_id"].as_str().unwrap().to_owned(),
            tui["registered"].as_bool().unwrap(),
            tui["receiver"].as_str().unwrap(),
        )
    };
    assert_eq!(tuis.len(), 2);
    assert_eq!(
        shown(0),
        ("family", family.owned.id.to_string(), true, "answering-sms")
    );
    assert_eq!(
        shown(1),
        (
            "personal",
            personal.owned.id.to_string(),
            false,
            "waiting-for-server"
        )
    );
    assert_eq!(
        tuis[0]["sessions"][0]["session_id"],
        "0199b3f0-7e11-7d02-9a4b-1c2d3e4f5a6b"
    );

    let text = status(server.home(), &[]);
    for line in [
        "Brain server  running",
        "Live TUIs     2",
        "    Receiver    on, answering an SMS",
        "    reconnecting to the server",
    ] {
        assert!(
            text.lines().any(|found| found == line),
            "missing `{line}` in:\n{text}"
        );
    }
    // Neither form shows what routes or authorizes anything.
    for private in [
        family.lease_id.to_string(),
        "57b162df-983a-45c3-ac7e-bad94eb27a99".to_owned(),
        server.home().display().to_string(),
    ] {
        assert!(!text.contains(&private), "{text}");
        assert!(!json.to_string().contains(&private), "{json}");
    }
}

#[test]
fn status_works_without_a_server_and_starts_none() {
    let home = tempfile::tempdir().expect("home");
    super::support::prepare_workspace_registry(home.path());
    let _family = family(home.path());
    let text = status(home.path(), &[]);
    assert!(
        text.starts_with("Brain server  not running\nLive TUIs     1\n"),
        "{text}"
    );
    assert!(text.contains("reconnecting to the server"), "{text}");
    let paths = brain::server::lifecycle::ServerPaths::from_home(home.path());
    assert!(!paths.process_record().exists());
}
