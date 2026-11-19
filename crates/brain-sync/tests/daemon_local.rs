//! Three of the convergence scenarios again, through two rclone daemons on one
//! local directory (plan unit M1.7). Skipped when `rclone` is not on `PATH`.

mod support;

use std::path::Path;

use brain_sync::remote::Remote;
use brain_sync::remote::daemon::find_rclone;
use support::local_daemon;
use support::scenarios;

/// Runs `scenario` with one daemon per replica, each with its own state
/// directory, all on one remote directory. Skips without rclone.
fn through_daemons(scenario: impl FnOnce(&mut dyn FnMut(&str) -> Box<dyn Remote>)) {
    if find_rclone().is_none() {
        eprintln!("skipping: rclone not on PATH");
        return;
    }
    let dir = tempfile::tempdir().expect("a scratch directory");
    let remote_dir = dir.path().join("remote");
    let mut make = |hardware: &str| -> Box<dyn Remote> {
        let state = dir.path().join(format!("daemon-{hardware}"));
        Box::new(daemon(&remote_dir, &state))
    };
    scenario(&mut make);
}

fn daemon(remote_dir: &Path, state: &Path) -> brain_sync::remote::daemon::RcloneDaemon {
    local_daemon(remote_dir, state).expect("rclone was found on PATH")
}

#[test]
fn two_replicas_converge_through_the_daemon() {
    through_daemons(|make| scenarios::disjoint_edits(make));
}

#[test]
fn r1_through_the_daemon() {
    through_daemons(|make| scenarios::r1(make));
}

#[test]
fn join_through_the_daemon_downloads_nothing() {
    through_daemons(|make| scenarios::join_identical(make));
}
