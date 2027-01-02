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

#[test]
fn receiver_status_does_not_attribute_a_background_lease_to_an_unregistered_tui() {
    use brain::server::control::RegistrationGate;
    use brain::server::lifecycle::ProcessRecord;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::time::Duration;

    // Holds one registration once. A second call means the server went away
    // and the handshake elected another, so it panics instead of blocking.
    // Channels, so that either side's panic releases the other.
    struct Gate(Option<(Sender<()>, Receiver<()>)>);
    impl RegistrationGate for Gate {
        fn after_connect(&mut self, _: &ProcessRecord) {
            let (connected, resume) = self
                .0
                .take()
                .expect("the held registration was retried: its server went away");
            connected.send(()).unwrap();
            resume.recv().unwrap();
        }
    }
    let gate = || {
        let (connected, on_connect) = mpsc::channel();
        let (resume, resumed) = mpsc::channel();
        (Gate(Some((connected, resumed))), on_connect, resume)
    };
    let server = RunningServer::start();
    let personal = personal(server.home());
    let family = family(server.home());
    server
        .client
        .register_generation(&family.registration(server.generation))
        .unwrap();
    // A slow computer can spend longer than a lease lasts on one round of checks.
    let family_lease = server.keep_alive(&family);
    let registration = personal.registration(server.generation);
    let mut background = registration.clone();
    background.tui_id = None;
    background.tui_pid = 0;
    server.client.start_background(&background).unwrap();
    // Each gate holds its registration open for a whole round of checks, longer
    // than the handshake that a real TUI gets.
    let patient = server
        .client
        .clone()
        .with_registration_timeout(Duration::from_secs(120));
    let client = patient.clone();
    let (held, connected, resume) = gate();
    let register = std::thread::spawn(move || {
        let mut registration = registration;
        client
            .connect_and_register_with_gate(&mut registration, held)
            .unwrap();
    });
    connected.recv().unwrap();
    let check = |activity: &str, background: bool| {
        let run = |args: &[&str]| {
            let output = Command::new(env!("CARGO_BIN_EXE_brain"))
                .args(args)
                .env("HOME", server.home())
                .env("NO_COLOR", "1")
                .env_remove("XDG_CONFIG_HOME")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        let expected = if activity == "idle" {
            "idle"
        } else {
            "waiting for the server"
        };
        let server_json: serde_json::Value =
            serde_json::from_str(&status(server.home(), &["--json"])).unwrap();
        let row = server_json["tuis"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tui| tui["workspace"] == "personal")
            .unwrap();
        assert_eq!(server_json["server"]["pid"], server.child.id());
        assert_eq!(row["receiver"], activity);
        for args in [
            &["-b", "personal", "receiver", "status"][..],
            &["-b", "personal", "receiver"][..],
        ] {
            assert!(run(args).contains(expected));
        }
        for args in [
            &["-b", "personal", "receiver", "status", "--json"][..],
            &["-b", "personal", "receiver", "--json"][..],
        ] {
            let json: serde_json::Value = serde_json::from_str(&run(args)).unwrap();
            assert_eq!(json["workspaces"][0]["activity"], activity);
            if background {
                assert_eq!(json["workspaces"][0]["tui_live"], true);
                assert_eq!(json["workspaces"][0]["accepting"], true);
            }
        }
        // Still the same server after the round.
        assert_eq!(
            server.client.connect_existing().unwrap().pid,
            server.child.id()
        );
    };
    check("waiting-for-server", true);
    resume.send(()).unwrap();
    register.join().unwrap();
    let personal_lease = server.keep_alive(&personal);
    check("idle", false);
    personal_lease.finish();
    server.client.unregister(personal.lease_id).unwrap();
    let client = patient;
    let mut registration = personal.registration(server.generation);
    let (held, connected, resume) = gate();
    let reconnect = std::thread::spawn(move || {
        client
            .connect_and_register_with_gate(&mut registration, held)
            .unwrap();
    });
    connected.recv().unwrap();
    check("waiting-for-server", false);
    resume.send(()).unwrap();
    reconnect.join().unwrap();
    let personal_lease = server.keep_alive(&personal);
    check("idle", false);
    personal_lease.finish();
    family_lease.finish();
}
