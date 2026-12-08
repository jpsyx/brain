//! The rehearsal's scratch directory (plan unit M6.6): on the root's volume,
//! filled with copy-on-write clones, and checked first to clone through the
//! rclone daemon too.

use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::process::Command;

use brain_sync::remote::daemon::{DaemonSpec, RcloneDaemon};
use serde_json::json;

/// The preflight's probe file: large enough that a copy which moves its
/// bytes shows in `df`, small enough to write in a moment.
const PROBE_BYTES: u64 = 512 * 1024 * 1024;

/// Stops the rehearsal unless `scratch` is on the volume of `root`: clones
/// work only within one volume.
pub fn require_same_volume(root: &Path, scratch: &Path) {
    let device = |path: &Path| {
        std::fs::metadata(path)
            .expect("a directory's metadata")
            .dev()
    };
    assert_eq!(
        device(root),
        device(scratch),
        "the scratch directory is on another volume than BRAIN_REHEARSAL_ROOT; \
         set BRAIN_REHEARSAL_SCRATCH to a directory on the root's volume"
    );
}

/// Clones the tree `from` to `to`, which must not exist, with `cp -cR`:
/// copy-on-write on APFS, keeping each file's modification time.
pub fn clone_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().expect("a parent")).expect("the clone's parent");
    let status = Command::new("cp")
        .arg("-cR")
        .arg(from)
        .arg(to)
        .status()
        .expect("run cp");
    assert!(status.success(), "cp -cR failed with {status}");
}

/// Free space on the volume of `path`, in KiB, as `df -k` reports it.
fn available_kib(path: &Path) -> u64 {
    let output = Command::new("df")
        .arg("-k")
        .arg(path)
        .output()
        .expect("run df");
    assert!(
        output.status.success(),
        "df -k failed with {}",
        output.status
    );
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .nth(1)
        .and_then(|line| line.split_whitespace().nth(3))
        .and_then(|column| column.parse().ok())
        .expect("df -k reports the available space")
}

/// Copies a large probe file through an rclone daemon between two
/// directories under `scratch`, and stops the rehearsal when free space
/// dropped by about its size: then the remote does not clone, and the full
/// run would need twice the workspace's size in free space.
pub fn preflight(scratch: &Path, rclone: &Path) {
    assert!(
        std::env::var_os("RCLONE_LOCAL_NO_CLONE").is_none(),
        "RCLONE_LOCAL_NO_CLONE is set: the rehearsal's remote would not clone"
    );
    let base = scratch.join("preflight");
    let (from, to) = (base.join("from"), base.join("to"));
    for directory in [&from, &to] {
        std::fs::create_dir_all(directory).expect("a preflight directory");
    }
    write_probe(&from.join("probe.bin"));
    let daemon = RcloneDaemon::start(DaemonSpec {
        rclone: rclone.to_path_buf(),
        env: Vec::new(),
        fs: to.display().to_string(),
        legacy_fs: None,
        state_dir: base.join("state"),
        log: brain_sync::log::noop_sink(),
    })
    .expect("an rclone daemon");

    let before = available_kib(scratch);
    daemon
        .rc_raw(
            "operations/copyfile",
            &json!({
                "srcFs": from.display().to_string(), "srcRemote": "probe.bin",
                "dstFs": to.display().to_string(), "dstRemote": "probe.bin",
            }),
        )
        .expect("the probe copy");
    settle(&to.join("probe.bin"));
    let after = available_kib(scratch);
    drop(daemon);

    let copied = std::fs::metadata(to.join("probe.bin"))
        .expect("the copied probe")
        .len();
    assert_eq!(copied, PROBE_BYTES, "the probe copy is whole");
    let dropped_kib = before.saturating_sub(after);
    println!(
        "REHEARSAL preflight: a {} MiB copy through the daemon used {} MiB of free space",
        PROBE_BYTES / (1024 * 1024),
        dropped_kib / 1024
    );
    assert!(
        dropped_kib * 1024 < PROBE_BYTES / 2,
        "the remote does not clone: a {} MiB copy used {} MiB of free space; \
         the rehearsal would need twice the workspace's size free",
        PROBE_BYTES / (1024 * 1024),
        dropped_kib / 1024
    );
    std::fs::remove_dir_all(&base).expect("remove the preflight directory");
}

/// Writes [`PROBE_BYTES`] of pseudo-random bytes to `path`.
fn write_probe(path: &Path) {
    let mut file = std::io::BufWriter::new(std::fs::File::create(path).expect("the probe"));
    let mut bytes = super::synthetic::Noise::new(0x5eed);
    let mut chunk = vec![0; 1024 * 1024];
    for _ in 0..PROBE_BYTES / 1024 / 1024 {
        bytes.fill(&mut chunk);
        file.write_all(&chunk).expect("the probe's bytes");
    }
    file.into_inner()
        .expect("the probe written")
        .sync_all()
        .expect("the probe on disk");
}

/// Flushes `path` to disk, so `df` counts the blocks it holds.
fn settle(path: &Path) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.sync_all())
        .expect("a file flushed to disk");
}
