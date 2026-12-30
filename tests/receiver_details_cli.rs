//! Bare `brain receiver` and the two address commands.
//!
//! These are the informational half of the receiver surface: what is this
//! machine's receiver configured as, and what address does it answer on.

#[path = "receiver_cli_support/mod.rs"]
mod support;

#[path = "support/live_tui.rs"]
mod live_tui;

use support::Machine;

/// A machine with one public origin and two workspaces, each answering on its
/// own number and address — which is what routes a message to one of them.
fn configured() -> Machine {
    let machine = Machine::new();
    machine.ok(&[
        "env",
        "set",
        "brain_receiver_public_url=https://brain.example.test",
    ]);
    for (workspace, phone, email) in [
        ("brain", "+12125550100", "brain@example.test"),
        ("family", "+12125550199", "family@example.test"),
    ] {
        machine.ok(&[
            "env",
            "set",
            "-w",
            workspace,
            &format!("twilio_from_number={phone}"),
        ]);
        machine.ok(&[
            "env",
            "set",
            "-w",
            workspace,
            &format!("resend_from_email={email}"),
        ]);
    }
    machine
}

#[test]
fn bare_receiver_reports_one_url_pair_and_every_registered_workspace() {
    let machine = configured();

    let listing = machine.ok(&["receiver"]);

    for workspace in ["brain", "family"] {
        assert!(
            listing.contains(&format!("Receiver details  {workspace}")),
            "{listing}"
        );
    }
    // The routing keys: which address belongs to which workspace.
    assert!(listing.contains("brain@example.test"), "{listing}");
    assert!(listing.contains("family@example.test"), "{listing}");
    assert!(listing.contains("+12125550100"), "{listing}");
    assert!(listing.contains("+12125550199"), "{listing}");
    // And the one URL pair they all share, printed once, naming no workspace.
    assert!(
        listing.contains("https://brain.example.test/sms"),
        "{listing}"
    );
    assert!(
        listing.contains("https://brain.example.test/email"),
        "{listing}"
    );
    assert_eq!(listing.matches("/sms").count(), 1, "{listing}");
    assert!(!listing.contains("/w/"), "{listing}");
    assert!(
        !listing.contains(&machine.ingress("family")),
        "no webhook URL names a workspace any more: {listing}"
    );
}

#[test]
fn the_workspace_selector_narrows_the_listing_to_that_workspace_alone() {
    let machine = configured();

    let listing = machine.ok(&["receiver", "-w", "family"]);

    assert!(listing.contains("Receiver details  family"), "{listing}");
    assert!(!listing.contains("Receiver details  brain"), "{listing}");
    assert!(!listing.contains("brain@example.test"), "{listing}");
}

#[test]
fn each_address_command_prints_the_bare_configured_value() {
    let machine = configured();

    // Bare and unstyled, so the answer pipes straight into another command.
    assert_eq!(machine.ok(&["receiver", "email"]), "brain@example.test\n");
    assert_eq!(machine.ok(&["receiver", "phone"]), "+12125550100\n");
    assert_eq!(
        machine.ok(&["receiver", "email", "-w", "family"]),
        "family@example.test\n"
    );
    assert_eq!(
        machine.ok(&["receiver", "phone", "-w", "family"]),
        "+12125550199\n"
    );
}

#[test]
fn an_unconfigured_address_names_the_variable_and_both_ways_to_set_it() {
    let machine = Machine::new();

    let output = machine.run(&["receiver", "email", "-w", "family"]);

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");
    assert!(
        stderr.contains("resend_from_email is unset for workspace family"),
        "{stderr}"
    );
    assert!(
        stderr.contains("brain receiver setup -w family"),
        "{stderr}"
    );
    assert!(
        stderr.contains("brain env set -w family resend_from_email="),
        "{stderr}"
    );
}

#[test]
fn an_unconfigured_workspace_reads_as_not_set_rather_than_failing_the_listing() {
    let machine = Machine::new();

    let listing = machine.ok(&["receiver"]);

    assert!(listing.contains("Receiver details  brain"), "{listing}");
    assert!(listing.contains("Receiver details  family"), "{listing}");
    assert!(listing.contains("not set"), "{listing}");
    // Without an origin there is no webhook URL, so none is invented.
    assert!(!listing.contains("/sms"), "{listing}");
    assert!(!listing.contains("/email"), "{listing}");
}

#[test]
fn the_listing_reports_addresses_but_never_a_provider_secret() {
    let machine = configured();
    for (name, value) in [
        ("twilio_auth_token", "private-twilio-token"),
        ("resend_sending_api_key", "private-resend-key"),
        ("resend_webhook_signing_secret", "private-signing-secret"),
    ] {
        machine.ok(&["env", "set", "-w", "brain", &format!("{name}={value}")]);
    }

    let listing = machine.ok(&["receiver"]);

    for secret in [
        "private-twilio-token",
        "private-resend-key",
        "private-signing-secret",
    ] {
        assert!(!listing.contains(secret), "leaked {secret} in:\n{listing}");
    }
    assert!(listing.contains("brain@example.test"), "{listing}");
}

#[test]
fn json_covers_the_same_workspaces_without_an_address() {
    let machine = configured();
    let read = |arguments: &[&str]| -> serde_json::Value {
        let text = machine.ok(arguments);
        for private in ["@example.test", "+12125550", "https://"] {
            assert!(!text.contains(private), "{text}");
        }
        serde_json::from_str(&text).expect("JSON")
    };
    let all = read(&["receiver", "--json"]);
    assert_eq!(all["schema_version"], 1);
    let names: Vec<_> = all["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|workspace| workspace["workspace"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["brain", "family"]);

    let one = read(&["receiver", "status", "-w", "family", "--json"]);
    let workspaces = one["workspaces"].as_array().unwrap();
    assert_eq!(workspaces.len(), 1);
    let mut family = workspaces[0].clone();
    assert!(family["workspace_id"].take().is_string());
    assert_eq!(
        family,
        serde_json::json!({
            "workspace": "family",
            "workspace_id": null,
            "state": "ready",
            "enabled": false,
            "tui_live": false,
            "server_running": false,
            "accepting": false,
            "owner": null,
            "activity": null
        })
    );
}

#[test]
fn a_recorded_live_tui_is_the_owner_until_the_record_cannot_be_read() {
    let machine = Machine::new();
    machine.ok(&["receiver", "start", "-w", "family"]);
    let tui = live_tui::own_tui(machine.home(), machine.workspace_id("family"), "family");
    let id = tui.id.to_string();
    let status = ["receiver", "status", "-w", "family"];
    let json = || -> serde_json::Value {
        let text = machine.ok(&["receiver", "status", "-w", "family", "--json"]);
        serde_json::from_str::<serde_json::Value>(&text).expect("JSON")["workspaces"][0].clone()
    };

    let text = machine.ok(&status);
    assert!(
        text.contains(&format!("Owner     TUI {}\n", &id[..8])),
        "{text}"
    );
    assert!(
        text.contains("Activity  waiting for the server\n"),
        "{text}"
    );
    let owned = json();
    assert_eq!(owned["state"], "ready");
    assert_eq!(owned["owner"], id.as_str());
    assert_eq!(owned["activity"], "waiting-for-server");

    let boot = brain::ownership::process::boot_id().expect("boot ID");
    std::fs::write(
        brain::ownership::schema::record_path(machine.home(), &boot),
        b"not a database, and long enough to be read as one....",
    )
    .expect("damage the record");

    let text = machine.ok(&status);
    assert!(text.contains("Owner     unknown\n"), "{text}");
    assert!(text.contains("Activity  unknown\n"), "{text}");
    let unknown = json();
    assert_eq!(unknown["state"], "live-state-unavailable");
    assert!(unknown["owner"].is_null() && unknown["activity"].is_null());
}

#[test]
fn json_is_refused_by_every_action_but_status() {
    let machine = Machine::new();

    for arguments in [
        ["receiver", "--json", "start"],
        ["receiver", "--json", "url"],
        ["receiver", "--json", "email"],
    ] {
        let output = machine.run(&arguments);

        assert!(!output.status.success(), "{arguments:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{arguments:?}: {output:?}");
        let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");
        assert!(stderr.contains("--json"), "{arguments:?}: {stderr}");
    }
    let listing = machine.ok(&["receiver", "-w", "brain"]);
    assert!(listing.contains("disabled"), "{listing}");
}
