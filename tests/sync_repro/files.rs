use std::fs::{File, FileTimes};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use brain::sync::args::{Direction, bisync_args, push_args};
use brain::sync::config::SyncConfig;

struct Pair {
    temporary: tempfile::TempDir,
    local: PathBuf,
    remote: PathBuf,
    workdir: PathBuf,
}

impl Pair {
    fn new() -> Option<Self> {
        if !Command::new("rclone")
            .arg("version")
            .output()
            .is_ok_and(|output| output.status.success())
        {
            eprintln!("skipping: rclone not on PATH");
            return None;
        }
        let temp = tempfile::tempdir().unwrap();
        let local = temp.path().join("local");
        let remote = temp.path().join("remote");
        let workdir = temp.path().join("listings");
        for directory in [&local, &remote, &workdir] {
            std::fs::create_dir_all(directory).unwrap();
        }
        for directory in [&local, &remote] {
            write_generation(&directory.join("RCLONE_TEST"), "marker", 0);
        }
        for name in ["one.md", "two.md", "three.md"] {
            std::fs::write(local.join(name), "unchanged").unwrap();
        }
        let pair = Self {
            temporary: temp,
            local,
            remote,
            workdir,
        };
        pair.edit("A: original\n", 0);
        pair.run(Direction::Resync);
        Some(pair)
    }

    fn edit(&self, text: &str, generation: u64) {
        write_generation(&self.local.join("note.md"), text, generation);
    }

    fn run(&self, direction: Direction) {
        let config: SyncConfig = serde_json::from_str("{}").unwrap();
        let local = self.local.to_str().unwrap();
        let remote = self.remote.to_str().unwrap();
        let args = if direction == Direction::Push {
            push_args(&config, local, remote)
        } else {
            bisync_args(
                &config,
                local,
                remote,
                self.workdir.to_str().unwrap(),
                direction,
            )
        };
        // Only local paths and Brain's production flags. No real rclone credentials.
        let output = Command::new("rclone")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.temporary.path())
            .args(["--config", "/dev/null"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "rclone {direction:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn write_generation(path: &Path, text: &str, generation: u64) {
    std::fs::write(path, text).unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(
            FileTimes::new()
                .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + generation * 60)),
        )
        .unwrap();
}

#[test]
#[ignore = "known bug; requires rclone: a pull reinstalls an earlier local upload"]
fn markdown_later_edit_survives_its_own_earlier_upload() {
    let Some(pair) = Pair::new() else {
        return;
    };
    pair.edit("B: saved draft\n", 1);
    pair.run(Direction::Push);
    assert_eq!(read(&pair.remote.join("note.md")), "B: saved draft\n");
    pair.edit("C: final text written after the upload\n", 2);
    pair.run(Direction::Pull);
    let conflicts = brain::sync::conflicts::rename_markers(&pair.local, "fixture", "2026-11-04");
    eprintln!(
        "primary after pull: {:?}; conflict copies: {conflicts}",
        read(&pair.local.join("note.md"))
    );
    if conflicts > 0 {
        eprintln!(
            "retained conflict: {:?}",
            read(&pair.local.join("note (conflict fixture 2026-11-04).md"))
        );
    }
    assert_eq!(
        read(&pair.local.join("note.md")),
        "C: final text written after the upload\n"
    );
    assert_eq!(
        conflicts, 0,
        "one author's sequential edits must not create a conflict"
    );
}

#[test]
#[ignore = "transport control; requires local rclone"]
fn markdown_later_edit_without_intermediate_upload_survives_pull() {
    let Some(pair) = Pair::new() else {
        return;
    };
    pair.edit("B: saved draft\n", 1);
    pair.edit("C: final text written after the draft\n", 2);
    pair.run(Direction::Pull);
    assert_eq!(
        read(&pair.local.join("note.md")),
        "C: final text written after the draft\n"
    );
    assert_eq!(
        read(&pair.remote.join("note.md")),
        "C: final text written after the draft\n"
    );
    assert_eq!(
        brain::sync::conflicts::rename_markers(&pair.local, "fixture", "2026-11-04"),
        0
    );
}
