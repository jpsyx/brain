//! Batch downloads through a real rclone daemon on a local directory.
//! Skipped when `rclone` is not on `PATH`.

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use brain_sync::remote::Remote;
use brain_sync::remote::daemon::find_rclone;
use support::local_daemon;
use support::measure::done;

/// Makes a directory traversable but not listable, and restores it on drop
/// so the scratch directory can be removed.
struct Unlistable(PathBuf);

impl Unlistable {
    fn new(dir: &Path) -> Self {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o111))
            .expect("make the directory unlistable");
        Self(dir.to_path_buf())
    }
}

impl Drop for Unlistable {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// As in the fetcher, the destination does not exist yet, and a name the
/// remote lacks is skipped.
#[test]
fn a_batch_download_never_lists_the_objects_directory() {
    if find_rclone().is_none() {
        eprintln!("skipping: rclone not on PATH");
        return;
    }
    let dir = tempfile::tempdir().expect("a scratch directory");
    let remote_dir = dir.path().join("remote");
    let objects = remote_dir.join("objects");
    let stored = [("ab/ab01", b"first\n"), ("cd/cd01", b"other\n")];
    for (name, bytes) in stored {
        let path = objects.join(name);
        fs::create_dir_all(path.parent().expect("a prefix")).expect("create a prefix");
        fs::write(path, bytes).expect("store an object");
    }
    let remote = local_daemon(&remote_dir, &dir.path().join("daemon")).expect("rclone on PATH");
    let dest = dir.path().join("batch");
    let names = ["ab/ab01", "cd/cd01", "ef/ef01"].map(str::to_owned);

    let _unlistable = Unlistable::new(&objects);
    assert!(fs::read_dir(&objects).is_err(), "objects/ is unlistable");
    done(
        &remote,
        remote.start_get_objects(&dest, &names),
        "the download ends Done",
    );

    for (name, bytes) in stored {
        assert_eq!(
            fs::read(dest.join(name)).expect("the object was delivered"),
            bytes,
            "{name}"
        );
    }
    assert!(!dest.join("ef/ef01").exists(), "a missing name is skipped");
}
