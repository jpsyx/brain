//! `brain sync`, `status`, `repair` and `brain check` under protocol 2,
//! through the binary (plan unit M5.2).

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use brain_sync::ledger::{Board, PendingKind};

use super::support::{
    Mac, WORKSPACE, World, assert_success, listing, object_path, set_sync, status, stderr, stdout,
    write,
};

const NOTE: &[u8] = b"# Note\n\nWritten on one Mac.\n";

/// The kinds of every request `mac` recorded, oldest first.
fn request_kinds(mac: &Mac) -> Vec<String> {
    let board = Board::open(&mac.state).expect("the ledger");
    (1..)
        .map_while(|id| board.request(id).expect("a request"))
        .map(|row| row.kind)
        .collect()
}

/// Every file under `directory` with its bytes.
fn contents(directory: &Path) -> BTreeMap<String, Vec<u8>> {
    listing(directory)
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(directory.join(&path)).expect("a file");
            (path, bytes)
        })
        .collect()
}

/// Positions of `lines` in `text`, panicking when one is missing.
fn positions(text: &str, lines: &[&str]) -> Vec<usize> {
    lines
        .iter()
        .map(|line| {
            text.find(line)
                .unwrap_or_else(|| panic!("missing {line:?} in\n{text}"))
        })
        .collect()
}

fn sync(world: &World, mac: &Mac, args: &[&str]) -> std::process::Output {
    let mut all = vec!["-w", WORKSPACE, "sync"];
    all.extend_from_slice(args);
    world.brain(mac, &all)
}

#[test]
fn sync_narrates_phases_and_exits_zero() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    write(&mac, "notes/hello.md", NOTE);

    let output = sync(&world, &mac, &[]);

    assert_success(&output, "brain sync");
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    let text = stderr(&output);
    let first = positions(&text, &["Checking local changes in family"])[0];
    let last = positions(&text, &["Sync complete: published 1 revision"])[0];
    assert!(first < last, "{text}");
    let phases = ["Uploading", "Checking the remote", "Applying"];
    let seen: Vec<usize> = phases.iter().filter_map(|line| text.find(line)).collect();
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{text}");
    assert!(seen.iter().all(|at| first < *at && *at < last), "{text}");
    assert!(object_path(&world.store(), NOTE).is_file());
}

#[test]
fn if_idle_returns_before_the_work_is_done() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    write(&mac, "big.bin", &vec![7_u8; 4 * 1024 * 1024]);

    let output = world.brain_with(
        &mac,
        &[("RCLONE_BWLIMIT", "32k")],
        &["-w", WORKSPACE, "sync", "--if-idle"],
    );

    assert_success(&output, "brain sync --if-idle");
    assert!(
        stderr(&output).contains("Queued a sync of family"),
        "{}",
        stderr(&output)
    );
    world.wait_until("the status shows the upload", || {
        status(&mac)
            .transfers
            .iter()
            .any(|transfer| transfer.upload)
    });
}

#[test]
fn push_does_not_apply_and_pull_does_not_publish() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    set_sync(&mac, "watch", serde_json::Value::Bool(false));
    assert_success(&sync(&world, &mac, &[]), "the first sync");
    let _lease = brain_sync::client::hold_open(&mac.state).expect("a frontend lease");

    write(&mac, "notes/later.md", NOTE);
    let pulled = sync(&world, &mac, &["--pull"]);
    assert_success(&pulled, "brain sync --pull");
    let text = stderr(&pulled);
    assert!(text.contains("Pull complete"), "{text}");
    for absent in ["Checking local changes", "Uploading", "published"] {
        assert!(!text.contains(absent), "{absent:?} in\n{text}");
    }
    assert!(
        !object_path(&world.store(), NOTE).exists(),
        "the pull published the local edit"
    );

    let pushed = sync(&world, &mac, &["--push"]);
    assert_success(&pushed, "brain sync --push");
    let text = stderr(&pushed);
    assert!(
        text.contains("Push complete: published 1 revision"),
        "{text}"
    );
    for absent in ["Checking the remote", "Applying", "applied"] {
        assert!(!text.contains(absent), "{absent:?} in\n{text}");
    }
    assert!(object_path(&world.store(), NOTE).is_file());
    assert_eq!(
        request_kinds(&mac).last().map(String::as_str),
        Some("publish"),
        "--push asks the runner for a publish only"
    );
    assert!(request_kinds(&mac).contains(&"discover".to_owned()));
}

#[test]
fn a_failed_sync_exits_one_and_keeps_retrying() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    write(&mac, "notes/hello.md", NOTE);
    let remote = world.remote();
    std::fs::set_permissions(&remote, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    let restore = Restore(remote);

    let output = sync(&world, &mac, &[]);

    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let text = stderr(&output);
    assert!(text.contains("Sync failed"), "{text}");
    assert!(text.contains("keeps retrying in the background"), "{text}");
    drop(restore);
    world.wait_until("the note arrives with no further command", || {
        object_path(&world.store(), NOTE).is_file()
    });
}

/// Makes a directory writable again when dropped.
struct Restore(std::path::PathBuf);

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn status_is_read_only() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    let cache = mac.home.join(".cache");
    // The first command on a Mac sets up Brain's own state; status adds none.
    assert_success(&sync(&world, &mac, &["status"]), "the first status");
    let before = listing(&cache);

    let output = sync(&world, &mac, &["status"]);

    assert_success(&output, "brain sync status");
    let text = stdout(&output);
    assert!(
        text.contains("Sync status of family (protocol 2)"),
        "{text}"
    );
    assert!(text.contains("not running"), "{text}");
    assert_eq!(listing(&cache), before, "the cache directory changed");
    assert!(!mac.state.exists());
    assert!(status(&mac).runner.is_none());
}

#[test]
fn status_lists_pending_paths_with_reasons() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    write(&mac, "notes/secret.md", NOTE);
    let secret = mac.root.join("notes/secret.md");
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let _restore = Restore(secret);
    write(
        &mac,
        "tasks/tasks.csv",
        b"this is not,a task table\n\"unterminated\n",
    );

    assert_success(&sync(&world, &mac, &[]), "brain sync");
    let output = sync(&world, &mac, &["status"]);

    assert_success(&output, "brain sync status");
    let text = stdout(&output);
    assert!(text.contains("notes/secret.md  cannot be read"), "{text}");
    assert!(
        text.contains("tasks/tasks.csv  not a valid table"),
        "{text}"
    );
}

#[test]
fn confirm_deletes_releases_a_held_mass_delete() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let b = world.mac("b");
    // One reconcile sees every deletion at once; a watcher could hand them
    // to the runner in batches of ten or fewer, which the guard allows.
    set_sync(&a, "watch", serde_json::Value::Bool(false));
    // Brain's own files count as live entities too, so most of the notes go.
    for n in 0..80 {
        write(
            &a,
            &format!("notes/{n:02}.md"),
            format!("note {n}\n").as_bytes(),
        );
    }
    assert_success(&sync(&world, &a, &[]), "a publishes");
    assert_success(&sync(&world, &b, &[]), "b joins");
    assert!(b.root.join("notes/00.md").is_file());

    for n in 0..75 {
        std::fs::remove_file(a.root.join(format!("notes/{n:02}.md"))).expect("a delete");
    }
    assert_success(&sync(&world, &a, &[]), "a holds the deletions");
    assert!(
        status(&a)
            .pending
            .iter()
            .any(|row| row.kind == PendingKind::DeleteGuard),
        "the guard holds the deletions"
    );
    assert_success(&sync(&world, &b, &[]), "b syncs");
    assert!(
        b.root.join("notes/00.md").is_file(),
        "held deletions spread"
    );

    assert_success(&sync(&world, &a, &["--confirm-deletes"]), "a confirms");
    assert!(
        !status(&a)
            .pending
            .iter()
            .any(|row| row.kind == PendingKind::DeleteGuard)
    );
    assert_success(&sync(&world, &b, &[]), "b syncs again");
    assert!(!b.root.join("notes/00.md").exists());
    assert!(b.root.join("notes/79.md").is_file());
}

#[test]
fn repair_reuploads_an_object_that_went_missing() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    write(&mac, "notes/hello.md", NOTE);
    assert_success(&sync(&world, &mac, &[]), "brain sync");
    let object = object_path(&world.store(), NOTE);
    std::fs::remove_file(&object).expect("the object goes missing");

    let output = sync(&world, &mac, &["repair"]);

    assert_success(&output, "brain sync repair");
    let text = stderr(&output);
    assert!(text.contains("Uploaded again: notes/hello.md"), "{text}");
    assert_eq!(std::fs::read(&object).expect("the object is back"), NOTE);
}

#[test]
fn repair_reports_an_object_nobody_has() {
    let Some(world) = World::new() else { return };
    let a = world.mac("a");
    let b = world.mac("b");
    write(&a, "notes/hello.md", NOTE);
    assert_success(&sync(&world, &a, &[]), "a publishes");
    std::fs::remove_file(object_path(&world.store(), NOTE)).expect("the object goes missing");

    let output = sync(&world, &b, &["repair"]);

    assert_success(&output, "brain sync repair");
    let text = stderr(&output);
    assert!(
        text.contains("Missing from the remote and not on this Mac: notes/hello.md"),
        "{text}"
    );
}

#[test]
fn check_previews_without_changing_anything() {
    let Some(world) = World::new() else { return };
    let mac = world.mac("a");
    write(&mac, "notes/hello.md", NOTE);
    assert_success(&sync(&world, &mac, &[]), "brain sync");
    brain_sync::client::stop_runner(&mac.state, super::support::LIVENESS).expect("stop");
    write(&mac, "notes/hello.md", b"# Note\n\nEdited since.\n");
    write(&mac, "notes/new.md", b"new\n");
    let ledger = std::fs::read(mac.state.join("ledger.db")).expect("the ledger");
    let remote = contents(&world.remote());

    let output = world.brain(&mac, &["-w", WORKSPACE, "check"]);

    assert_success(&output, "brain check");
    let text = stdout(&output);
    assert!(text.contains("Would publish"), "{text}");
    assert!(text.contains("notes/hello.md"), "{text}");
    assert!(text.contains("notes/new.md"), "{text}");
    assert!(text.contains("Last checked the remote"), "{text}");
    assert_eq!(
        std::fs::read(mac.state.join("ledger.db")).expect("the ledger"),
        ledger
    );
    assert_eq!(contents(&world.remote()), remote, "the remote changed");
    assert!(status(&mac).runner.is_none(), "check started a runner");
}
