//! `brain sync protect` and `unprotect` under protocol 2, through the
//! binary (plan unit M5.8).

use serde_json::Value;

use super::support::{WORKSPACE, World, assert_success, set_sync, stderr, stdout, write};

const NOTE: &str = "notes/a.md";

fn read(mac: &super::support::Mac) -> String {
    std::fs::read_to_string(mac.root.join(NOTE)).expect("the note")
}

#[test]
fn protect_and_unprotect_round_trip() {
    let Some(world) = World::new() else { return };
    let (a, b) = (world.mac("a"), world.mac("b"));
    for mac in [&a, &b] {
        set_sync(mac, "watch", Value::Bool(false));
    }
    write(&a, NOTE, b"old\n");
    for mac in [&a, &b] {
        assert_success(
            &world.brain(mac, &["-w", WORKSPACE, "sync"]),
            "sharing the note",
        );
    }

    let output = world.brain(&b, &["-w", WORKSPACE, "sync", "protect", NOTE]);
    assert_success(&output, "brain sync protect");
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    assert!(
        stderr(&output).contains("Protected notes/a.md"),
        "{}",
        stderr(&output)
    );

    write(&a, NOTE, b"new\n");
    assert_success(
        &world.brain(&a, &["-w", WORKSPACE, "sync"]),
        "publishing an edit",
    );
    assert_success(
        &world.brain(&b, &["-w", WORKSPACE, "sync"]),
        "a sync under the lease",
    );
    assert_eq!(read(&b), "old\n", "the protected file is not replaced");
    let status = world.brain(&b, &["-w", WORKSPACE, "sync", "status"]);
    assert_success(&status, "brain sync status");
    assert!(
        stdout(&status).contains("notes/a.md  protected by hand · a change waits"),
        "{}",
        stdout(&status)
    );

    let output = world.brain(&b, &["-w", WORKSPACE, "sync", "unprotect", NOTE]);
    assert_success(&output, "brain sync unprotect");
    assert!(
        stderr(&output).contains("Stopped protecting notes/a.md"),
        "{}",
        stderr(&output)
    );

    world.wait_until("the held change applies", || read(&b) == "new\n");
    let status = world.brain(&b, &["-w", WORKSPACE, "sync", "status"]);
    assert!(
        !stdout(&status).contains("Protected"),
        "{}",
        stdout(&status)
    );
}

#[test]
fn protect_without_a_path_or_a_terminal_names_the_argument() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");

    let output = world.brain(&mac, &["-w", WORKSPACE, "sync", "protect"]);

    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("brain sync protect -w"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn an_owner_pid_protects_while_that_process_runs() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    let mut editor = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .expect("a stand-in editor");
    let pid = editor.id().to_string();

    let output = world.brain(
        &mac,
        &[
            "-w",
            WORKSPACE,
            "sync",
            "protect",
            "--owner-pid",
            &pid,
            NOTE,
        ],
    );
    assert_success(&output, "brain sync protect --owner-pid");
    let status = world.brain(&mac, &["-w", WORKSPACE, "sync", "status"]);
    assert!(
        stdout(&status).contains(&format!("notes/a.md  open in an editor (pid {pid})")),
        "{}",
        stdout(&status)
    );

    editor.kill().expect("end the editor");
    editor.wait().expect("reap the editor");
    let output = world.brain(
        &mac,
        &[
            "-w",
            WORKSPACE,
            "sync",
            "protect",
            "--owner-pid",
            &pid,
            NOTE,
        ],
    );
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("is not running"),
        "{}",
        stderr(&output)
    );
}
