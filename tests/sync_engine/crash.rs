//! A runner killed in the middle of its work, through the binary (design
//! 4.12 enforcement, plan unit M5.10). Nothing waits on the dead runner, and
//! the next runner any command starts finishes its work.

use std::path::Path;

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::Value;

use super::held::hold_upload;
use super::support::{
    LIVENESS, Mac, WORKSPACE, World, assert_success, listing, object_path, set_sync, status,
    wait_until_or, write,
};
use super::tui::{Stub, Tui};

const FILES: usize = 200;

/// Kills the runner the lock file names with `SIGKILL`, so it cleans up
/// nothing, and waits until the lock is free.
pub(super) fn kill_runner(world: &World, mac: &Mac) {
    let runner = status(mac).runner.expect("a runner holds the lock");
    kill(
        Pid::from_raw(i32::try_from(runner.pid).expect("a process ID")),
        Signal::SIGKILL,
    )
    .expect("the runner is killed");
    world.wait_until("the killed runner lets go of the lock", || {
        status(mac).runner.is_none_or(|now| now != runner)
    });
}

pub(super) fn add_task(world: &World, mac: &Mac, name: &str) {
    assert_success(
        &world.brain(
            mac,
            &[
                "-w",
                WORKSPACE,
                "tasks",
                "add",
                "--name",
                name,
                "--type",
                "personal",
                "--priority",
                "p2",
            ],
        ),
        "brain tasks add",
    );
}

/// All 200 notes take about 47 s at the 32 KiB/s throttle below, so the install
/// outlasts a slow agent start ([`LIVENESS`]).
fn note(n: usize) -> (String, Vec<u8>) {
    (
        format!("notes/{n:03}.md"),
        format!("# Note {n}\n\n{}\n", "Words to download. ".repeat(400)).into_bytes(),
    )
}

/// How many of the 200 notes `mac` holds with the right bytes.
fn installed(mac: &Mac) -> usize {
    (0..FILES)
        .filter(|n| {
            let (path, bytes) = note(*n);
            std::fs::read(mac.root.join(path)).is_ok_and(|held| held == bytes)
        })
        .count()
}

/// True while `mac`'s status shows the notes' bytes downloading: a batch
/// of objects (`<n> files`) or one note, not a head or a segment.
fn fetching_notes(mac: &Mac) -> bool {
    status(mac).transfers.iter().any(|transfer| {
        !transfer.upload
            && (transfer.label.ends_with(" files") || transfer.label.starts_with("notes/"))
    })
}

/// "Mid install" is while the pass that installs the notes fetches their
/// bytes: one batch carries all 200, and each lands as soon as the batch
/// arrives, so the kill falls inside the apply that installs them.
#[test]
fn killing_the_runner_mid_install_needs_no_manual_sync() {
    let Some(world) = World::new() else { return };
    let (a, b) = (world.mac("a"), world.mac("b"));
    for mac in [&a, &b] {
        set_sync(mac, "watch", Value::Bool(false));
        assert_success(&world.brain(mac, &["-w", WORKSPACE, "sync"]), "joining");
    }
    brain_sync::client::stop_runner(&b.state, LIVENESS).expect("b's runner stops");
    for n in 0..FILES {
        let (path, bytes) = note(n);
        write(&a, &path, &bytes);
    }
    assert_success(&world.brain(&a, &["-w", WORKSPACE, "sync"]), "a publishes");
    let throttle = [("RCLONE_BWLIMIT", "32k")];
    let pull = ["-w", WORKSPACE, "sync", "--if-idle"];
    assert_success(
        &world.brain_with(&b, &throttle, &pull),
        "b starts installing",
    );
    world.wait_until("b fetches the notes", || fetching_notes(&b));

    kill_runner(&world, &b);

    // An agent session starts at once while the install is unfinished. The
    // runner the TUI starts is throttled the same way, so it cannot finish
    // the install first; it is stopped after, so the next runner is the one
    // a task command starts.
    let stub = Stub::install(&b);
    let tui = Tui::open_with(&world, &b, &throttle, &[]);
    wait_until_or(
        "the stub agent starts",
        || !stub.starts().is_empty(),
        || tui.screen(),
    );
    assert!(installed(&b) < FILES, "the agent waited for the install");
    tui.quit();
    // The TUI found no runner alive and started one. It may still be on its
    // way to the lock; stopping before it holds it would let it serve the
    // task command's request instead.
    world.wait_until("the TUI's runner holds the lock", || {
        status(&b).runner.is_some()
    });
    brain_sync::client::stop_runner(&b.state, LIVENESS).expect("the TUI's runner stops");
    assert!(
        installed(&b) < FILES,
        "the install finished before the task command"
    );

    add_task(&world, &b, "Water the ferns");

    wait_until_or(
        "b converges with no brain sync",
        || installed(&b) == FILES,
        || format!("{} of {FILES} installed; {:?}", installed(&b), status(&b)),
    );
}

/// Every segment line of the store that sets `path`.
fn revisions_setting(store: &Path, path: &str) -> usize {
    listing(&store.join("logs"))
        .into_iter()
        .filter(|segment| {
            Path::new(segment)
                .extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .flat_map(|segment| {
            std::fs::read_to_string(store.join("logs").join(segment))
                .expect("a segment")
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|line| {
            let revision: Value = serde_json::from_str(line).expect("a revision");
            revision["mutations"]
                .as_array()
                .expect("mutations")
                .iter()
                .any(|mutation| mutation["target"]["file"] == path)
        })
        .count()
}

/// The runner dies with part of the held upload sent. The runner a task
/// command starts sends it again and publishes it in one revision.
#[test]
fn killing_the_runner_mid_upload_publishes_exactly_once() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    hold_upload(&world, &a);
    world.wait_until("some of the upload is sent", || {
        status(&a)
            .transfers
            .iter()
            .any(|transfer| transfer.upload && transfer.bytes > 0)
    });

    kill_runner(&world, &a);
    add_task(&world, &a, "Water the ferns");

    world.wait_until("the upload is published", || {
        status(&a).outbox == 0 && revisions_setting(&world.store(), "big.bin") > 0
    });
    assert_eq!(revisions_setting(&world.store(), "big.bin"), 1);
    let bytes = std::fs::read(a.root.join("big.bin")).expect("the held file");
    assert_eq!(
        std::fs::read(object_path(&world.store(), &bytes)).expect("the object"),
        bytes
    );
}
