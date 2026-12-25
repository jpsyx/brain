//! The runner as a process (plan unit M4.2): a killed runner leaves its
//! work to the next one, and `stop_runner` escalates to `SIGTERM` and then
//! `SIGKILL` when a runner does not stop. Skipped without `rclone` or
//! `python3`; every wait is for a condition.

mod support;

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use brain_sync::client::{
    self, RequestArgs, RequestKind, RequestOutcome, ensure_runner, stop_runner,
};
use brain_sync::remote::daemon::find_rclone;
use brain_sync::runner::{LOCK_FILE, owner};
use support::example::{self, Reaper};
use support::replica::{LIVENESS, wait_until};
use support::runner::object_key;

#[test]
fn the_example_is_built_for_the_profile_the_tests_run_in() {
    // `<target>/<profile>/deps/<test>` and `<target>/<profile>/examples/engine`.
    let profile_directory = |binary: &Path| {
        binary
            .ancestors()
            .nth(2)?
            .file_name()
            .map(ToOwned::to_owned)
    };
    let running = std::env::current_exe().expect("the running test binary");
    if example::profile_of(&running).is_some() {
        assert_eq!(
            profile_directory(example::binary()),
            profile_directory(&running)
        );
    }
}

#[test]
fn the_profile_is_the_directory_above_the_test_binarys_deps() {
    for (test_binary, profile) in [
        ("/t/debug/deps/runner-1a", Some("dev")),
        ("/t/release/deps/runner-1a", Some("release")),
        ("/t/fast-test/deps/runner-1a", Some("fast-test")),
        ("/t/runner-1a", None),
    ] {
        assert_eq!(example::profile_of(Path::new(test_binary)), profile);
    }
}

#[test]
fn killing_the_runner_process_leaves_work_for_the_next() {
    if find_rclone().is_none() {
        eprintln!("skipping: rclone not on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let _reaper = Reaper(dir.path());
    let home = dir.path().join("home");
    let remote = dir.path().join("remote");
    fs::create_dir_all(home.join(".config")).unwrap();
    fs::create_dir_all(&remote).unwrap();
    let space = example::Space::new(dir.path(), "a");
    example::binary();
    fs::write(space.root.join("kept.md"), "kept\n").unwrap();
    // A store of another workspace: the first runner's passes fail, so it
    // is still working on the request when it is killed. It is killed once
    // its daemon is up, outside the daemon-start race (see the Backlog).
    let foreign = remote.join("format.json");
    fs::write(
        &foreign,
        r#"{"protocol":2,"workspace":"00000000-0000-4000-8000-000000000000"}"#,
    )
    .unwrap();
    let id = client::enqueue(&space.state, RequestKind::Sync, &RequestArgs::default()).unwrap();

    let mut first = example::spawn_runner(&space, &remote, &home);
    let pid = first.id();
    let board = brain_sync::ledger::Board::open(&space.state).unwrap();
    wait_until(|| {
        owner(&space.state)
            .unwrap()
            .is_some_and(|info| info.pid == pid)
            && board
                .attempts()
                .unwrap()
                .iter()
                .any(|attempt| attempt.outcome.as_deref() == Some("failed"))
    });
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(owner(&space.state).unwrap().is_none());
    let row = brain_sync::ledger::Board::open(&space.state)
        .unwrap()
        .request(id.0)
        .unwrap()
        .unwrap();
    assert!(row.done.is_none(), "the killed runner could not serve");
    fs::remove_file(&foreign).unwrap();

    let mut children: Vec<Child> = Vec::new();
    let started = ensure_runner(&space.state, &mut || {
        children.push(example::spawn_runner(&space, &remote, &home));
        Ok(())
    })
    .unwrap();
    assert!(started);
    // The killed runner's failure is still on the row until a pass serves it.
    wait_until(|| board.request(id.0).unwrap().unwrap().done.is_some());
    let outcome = client::wait(&space.state, id, LIVENESS, &mut |_| {}).unwrap();
    assert_eq!(outcome, RequestOutcome::Done);
    assert!(remote.join(object_key("kept\n")).is_file());

    stop_runner(&space.state, LIVENESS).unwrap();
    assert!(owner(&space.state).unwrap().is_none());
    for mut child in children {
        child.wait().unwrap();
    }
}

/// Holds the election lock like a runner, never reads a request, and with
/// `ignore` also ignores `SIGTERM`.
const WEDGED: &str = r#"
import fcntl, json, os, signal, sys, time
if sys.argv[2] == "ignore":
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
f = open(sys.argv[1], "a+")
fcntl.flock(f, fcntl.LOCK_EX)
f.seek(0)
f.truncate()
f.write(json.dumps({"pid": os.getpid(), "started_ms": int(time.time() * 1000), "version": "wedged"}))
f.flush()
while True:
    time.sleep(1)
"#;

fn wedged(state: &Path, mode: &str) -> Child {
    fs::create_dir_all(state).unwrap();
    Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(WEDGED)
        .arg(state.join(LOCK_FILE))
        .arg(mode)
        .stdin(Stdio::null())
        .spawn()
        .expect("start python3")
}

#[test]
fn stop_runner_escalates_to_sigterm_then_sigkill() {
    let has_python = Command::new("python3")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !has_python {
        eprintln!("skipping: python3 not on PATH");
        return;
    }
    for (mode, signal) in [("term", 15), ("ignore", 9)] {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let mut child = wedged(&state, mode);
        let pid = child.id();
        wait_until(|| owner(&state).unwrap().is_some_and(|info| info.pid == pid));

        stop_runner(&state, Duration::from_millis(100)).unwrap();

        assert!(owner(&state).unwrap().is_none(), "{mode}");
        let status = child.wait().unwrap();
        assert_eq!(status.signal(), Some(signal), "{mode}: {status:?}");
    }
}
