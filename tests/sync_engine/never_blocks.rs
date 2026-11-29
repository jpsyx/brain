//! Nothing in Brain waits for a running sync (design 4.12, plan unit
//! M5.10). Each test holds a 4 MiB upload in flight at 4 KiB/s, then shows
//! that its action finished while that upload was still running: by order
//! against the transfer, never by elapsed time.

use std::os::unix::fs::PermissionsExt as _;

use super::held::{assert_still_uploading, hold_upload};
use super::legacy::{genesis_done, legacy_synced, migration};
use super::migration::{NOTES, big_bytes, copying_big, queue_sync};
use super::receiver;
use super::setup::{empty_bucket, setup};
use super::support::{
    Mac, WORKSPACE, WORKSPACE_ID, World, assert_success, object_path, set_sync, status, stderr,
    wait_until_or, write,
};
use super::tui::{Stub, Tui};

/// The prompt that seeds the daily-triage skill session.
const TRIAGE_PROMPT: &str = "/triage";

#[test]
fn a_task_command_completes_during_a_transfer() {
    let Some(world) = World::new() else { return };
    let (a, b) = (world.mac("a"), world.mac("b"));
    for mac in [&a, &b] {
        assert_success(
            &world.brain(mac, &["-w", WORKSPACE, "sync"]),
            "joining the store",
        );
    }
    hold_upload(&world, &a);

    let output = world.brain(
        &a,
        &[
            "-w",
            WORKSPACE,
            "tasks",
            "add",
            "--name",
            "Water the ferns",
            "--type",
            "personal",
            "--priority",
            "p2",
        ],
    );

    assert_success(&output, "brain tasks add");
    assert_still_uploading(&world, &a, "brain tasks add");
    let tasks = std::fs::read_to_string(a.root.join("tasks/tasks.csv")).expect("the tasks");
    assert!(tasks.contains("Water the ferns"), "{tasks}");
    // The small change is not held behind the large one either.
    world.wait_until("the task reaches b", || {
        std::fs::read_to_string(b.root.join("tasks/tasks.csv"))
            .is_ok_and(|text| text.contains("Water the ferns"))
    });
    assert_still_uploading(&world, &a, "the task reaching b");
}

/// Opens the TUI of `mac` and waits until its main agent session started.
fn open_with_agent(world: &World, mac: &Mac, stub: &Stub) -> Tui {
    let before = stub.starts().len();
    let tui = Tui::open(world, mac, &[]);
    wait_until_or(
        "the stub agent starts",
        || stub.starts().len() > before,
        || tui.screen(),
    );
    tui
}

#[test]
fn the_tui_opens_and_starts_its_agent_during_a_transfer() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let stub = Stub::install(&a);
    hold_upload(&world, &a);

    let tui = open_with_agent(&world, &a, &stub);

    assert_still_uploading(&world, &a, "opening the TUI and starting its agent");
    tui.quit();
}

#[test]
fn daily_triage_starts_during_a_transfer() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let stub = Stub::install(&a);
    hold_upload(&world, &a);
    let tui = open_with_agent(&world, &a, &stub);

    // The nudge is due: a fresh workspace has today's triage habit undone.
    tui.wait_for_text("Today's triage isn't done. Run it now?");
    tui.send(b"y");

    wait_until_or(
        "the daily-triage session's agent starts",
        || stub.started_with(TRIAGE_PROMPT) > 0,
        || tui.screen(),
    );
    assert_still_uploading(&world, &a, "starting daily triage");
    assert!(
        !tui.screen().contains("waiting for workspace sync"),
        "the session was queued:\n{}",
        tui.screen()
    );
    tui.quit();
}

#[test]
fn quitting_and_reopening_starts_the_agent_at_once() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let stub = Stub::install(&a);
    hold_upload(&world, &a);
    open_with_agent(&world, &a, &stub).quit();
    assert_still_uploading(&world, &a, "quitting the TUI");

    let tui = open_with_agent(&world, &a, &stub);

    assert_still_uploading(&world, &a, "reopening the TUI and starting its agent");
    tui.quit();
}

#[test]
fn a_receiver_run_starts_within_three_seconds_during_a_transfer() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let stub = Stub::install(&a);
    receiver::enable(&a);
    hold_upload(&world, &a);
    let tui = open_with_agent(&world, &a, &stub);
    wait_until_or(
        "the TUI elects the shared server",
        || receiver::server_port(&a).is_some(),
        || tui.screen(),
    );
    let port = receiver::server_port(&a).expect("a port");

    let response = receiver::post_sms(port, "SM0123456789abcdef0123456789abcdef", RECEIVER_PROMPT);

    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(
        !response.contains("sync"),
        "the receipt mentions sync: {response}"
    );
    // The run waits for a discover at most 3 s, then starts on local
    // state: long before the held upload ends.
    wait_until_or(
        "the receiver run's agent starts",
        || stub.started_with(RECEIVER_PROMPT) > 0,
        || tui.screen(),
    );
    assert_still_uploading(&world, &a, "starting the receiver run");
    tui.quit();
}

const RECEIVER_PROMPT: &str = "What is due today";

/// A directory holding a `curl` that records that it ran and fails as if
/// offline, and the record it leaves: the first stage of `brain share` that
/// needs the real network.
fn offline_curl(mac: &Mac) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = mac.home.join("offline");
    std::fs::create_dir_all(&dir).expect("a shim directory");
    let marker = mac.home.join("curl-ran");
    let script = dir.join("curl");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\nexit 7\n", marker.display()),
    )
    .expect("the offline curl");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("an executable shim");
    (dir, marker)
}

#[test]
fn share_is_not_refused_during_a_transfer() {
    let Some(world) = World::new() else { return };
    empty_bucket(&world);
    let a = world.mac("a");
    // Share checks the remote's workspace identity, which setup publishes.
    assert_success(&setup(&world, &a, &[]), "setup");
    write(&a, "notes/shared.md", b"# Shared\n");
    hold_upload(&world, &a);
    let (offline, curl_ran) = offline_curl(&a);
    let path = world
        .environment(&a)
        .into_iter()
        .find_map(|(name, value)| (name == "PATH").then_some(value))
        .expect("a PATH");
    let mut search = offline.into_os_string();
    search.push(":");
    search.push(path);

    let output = world.brain_with(
        &a,
        &[("PATH", search.to_str().expect("a UTF-8 PATH"))],
        &[
            "-w",
            WORKSPACE,
            "share",
            a.root
                .join("notes/shared.md")
                .to_str()
                .expect("a UTF-8 path"),
        ],
    );

    let text = stderr(&output);
    assert!(!text.contains("already running"), "{text}");
    assert!(
        text.contains("Checking private bucket access and download credentials"),
        "{text}"
    );
    assert!(
        curl_ran.exists(),
        "share stopped before the network: {text}"
    );
    assert_still_uploading(&world, &a, "brain share");
}

#[test]
fn sync_setup_stops_the_runner_and_proceeds_during_a_transfer() {
    let Some(world) = World::new() else { return };
    empty_bucket(&world);
    let a = world.mac("a");
    hold_upload(&world, &a);
    let held = status(&a).runner;

    // The runner wrote the store before any setup published a manifest.
    let output = setup(&world, &a, &["--adopt-workspace-id", WORKSPACE_ID]);

    assert_success(&output, "setup during a transfer");
    let text = stderr(&output);
    assert!(text.contains("Stopping the sync runner"), "{text}");
    assert!(!text.contains("another sync owns"), "{text}");
    assert_ne!(
        status(&a).runner,
        held,
        "the runner of the transfer was stopped"
    );
}

#[test]
fn a_small_edit_on_the_other_mac_arrives_during_a_transfer() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let b = world.mac("b");
    for mac in [&a, &b] {
        assert_success(
            &world.brain(mac, &["-w", WORKSPACE, "sync"]),
            "joining the store",
        );
    }
    // Only the runner's own polling may bring the note to a.
    set_sync(&a, "watch", serde_json::Value::Bool(false));
    hold_upload(&world, &a);

    write(&b, "notes/small.md", NOTE);
    assert_success(&world.brain(&b, &["-w", WORKSPACE, "sync"]), "b publishes");

    // a's throttle is one budget for both directions, so each of the few
    // small downloads (head, segment, note) waits for tokens the upload
    // also draws on: allow for that, while the upload needs far longer.
    world.wait_until_within("b's note reaches a", SHARED_THROTTLE, || {
        std::fs::read(a.root.join("notes/small.md")).is_ok_and(|bytes| bytes == NOTE)
    });
    assert_still_uploading(&world, &a, "receiving b's note");
}

const NOTE: &[u8] = b"# Small\n\nFrom b.\n";

/// How long downloads that share a's 4 KiB/s budget with its upload may
/// take: a few times what they take, and a small part of the upload's
/// 1,000 s.
const SHARED_THROTTLE: std::time::Duration = std::time::Duration::from_secs(120);

/// True while `mac`'s migration report shows an unfinished genesis and the
/// throttled `big.bin` copy is in flight.
fn genesis_copying(mac: &Mac) -> bool {
    copying_big(mac)
        && migration(mac)
            .is_some_and(|report| report.mode == "genesis" && report.finished_ms.is_none())
}

/// Panics unless `mac`'s held genesis is still copying `big` and its object
/// has not arrived in the store yet: `what` completed before genesis did.
fn assert_genesis_in_flight(world: &World, mac: &Mac, big: &[u8], what: &str) {
    let copying = copying_big(mac);
    let done = genesis_done(mac);
    let arrived = object_path(&world.store(), big).exists();
    assert!(
        copying && !done && !arrived,
        "{what} finished only after the held genesis (copying {copying}, done {done}, arrived {arrived}); status: {:?}; report: {:?}",
        status(mac),
        migration(mac),
    );
}

#[test]
fn the_tui_opens_and_starts_its_agent_during_a_genesis() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let big = big_bytes();
    let mut files: Vec<(&str, &[u8])> = NOTES.to_vec();
    files.push(("big.bin", &big));
    legacy_synced(&world, &a, &files);
    let stub = Stub::install(&a);

    queue_sync(&world, &a, &[("RCLONE_BWLIMIT", "4k")]);
    wait_until_or(
        "the held genesis copy is under way",
        || genesis_copying(&a),
        || format!("status: {:?}; report: {:?}", status(&a), migration(&a)),
    );

    let tui = open_with_agent(&world, &a, &stub);
    assert_genesis_in_flight(&world, &a, &big, "opening the TUI and starting its agent");
    tui.quit();
    assert_genesis_in_flight(&world, &a, &big, "quitting the TUI during genesis");

    let reopened = open_with_agent(&world, &a, &stub);
    assert_genesis_in_flight(
        &world,
        &a,
        &big,
        "reopening the TUI and starting its agent during genesis",
    );
    reopened.quit();
}

#[test]
fn opening_the_tui_starts_a_genesis_while_its_agent_stays_usable() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let big = big_bytes();
    let mut files: Vec<(&str, &[u8])> = NOTES.to_vec();
    files.push(("big.bin", &big));
    legacy_synced(&world, &a, &files);
    let stub = Stub::install(&a);

    // Opening Brain directly binds the legacy block, starts genesis in the
    // background, and launches the agent without waiting for the store build.
    let tui = Tui::open_with(&world, &a, &[("RCLONE_BWLIMIT", "4k")], &[]);
    wait_until_or(
        "the stub agent starts",
        || !stub.starts().is_empty(),
        || tui.screen(),
    );
    wait_until_or(
        "opening the TUI starts the held genesis copy",
        || genesis_copying(&a),
        || {
            format!(
                "status: {:?}; report: {:?}\n{}",
                status(&a),
                migration(&a),
                tui.screen()
            )
        },
    );
    assert_genesis_in_flight(&world, &a, &big, "opening the TUI to start genesis");
    tui.quit();

    let reopened = open_with_agent(&world, &a, &stub);
    assert_genesis_in_flight(
        &world,
        &a,
        &big,
        "starting a fresh agent session while the TUI-started genesis runs",
    );
    reopened.quit();
}
