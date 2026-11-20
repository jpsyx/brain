//! The join measurement of the scale harness (M2 review): one replica
//! publishes a generated workspace, then a second joins it, discovering every
//! revision and installing every file.

use std::time::Duration;

use brain_sync::Work;
use brain_sync::remote::Remote;
use brain_sync::remote::daemon::find_rclone;
use brain_sync::testing::MemoryRemote;

use super::measure::time;
use super::replica::{Replica, workspace};
use super::scale::small_files;

/// How long publishing or joining a fixture may take.
const SETTLE: Duration = Duration::from_secs(900);

/// Publishes `n` generated files from one replica on `remote()`, then times
/// a second replica on `remote()` joining. Returns the join time.
pub fn join(n: usize, remote: &mut dyn FnMut() -> Box<dyn Remote>) -> Duration {
    let mut a = Replica::new(remote(), workspace(10), "hw-join-a");
    a.sync();
    small_files(&a.root(), n, 0x101e);
    a.engine
        .run_until_settled(&Work::all(), SETTLE)
        .expect("the fixture publishes");

    let mut b = Replica::new(remote(), workspace(10), "hw-join-b");
    let (took, report) = time(|| {
        b.engine
            .run_until_settled(&Work::all(), SETTLE)
            .expect("the replica joins")
    });
    assert_eq!(report.applied.len(), n, "every file is installed");
    assert_eq!(b.tree().len(), n);
    took
}

/// [`join`] on a memory remote.
pub fn on_memory(n: usize) -> Duration {
    let remote = MemoryRemote::new();
    join(n, &mut || Box::new(remote.clone()))
}

/// [`join`] through an rclone daemon per replica on one local directory, or
/// `None` with a skip line when `rclone` is not on `PATH`.
pub fn through_a_daemon(n: usize) -> Option<Duration> {
    if find_rclone().is_none() {
        eprintln!("skipping: rclone not on PATH");
        return None;
    }
    let dir = tempfile::tempdir().expect("a scratch directory");
    let remote_dir = dir.path().join("remote");
    let mut daemons = 0;
    let mut remote = || -> Box<dyn Remote> {
        daemons += 1;
        let state = dir.path().join(format!("daemon-{daemons}"));
        Box::new(super::local_daemon(&remote_dir, &state).expect("rclone is on PATH"))
    };
    Some(join(n, &mut remote))
}
