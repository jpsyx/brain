//! Fixtures and probes for the opt-in scale harness (plan unit M2.8):
//! generated workspaces, a sparse large file, free disk space, the peak
//! resident size of a process tree, and a local remote's head.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use brain_sync::testing::Rng;
use brain_sync::{StreamId, layout};
use serde_json::Value as Json;

pub const MIB: u64 = 1024 * 1024;
pub const GIB: u64 = 1024 * MIB;
/// How often a process's resident size is sampled.
const SAMPLE: Duration = Duration::from_millis(50);

/// Writes `n` files of 200 to 4,000 bytes from a generator seeded with
/// `seed`, spread over three levels of directories. Every file's content
/// differs. Returns the bytes written.
pub fn small_files(root: &Path, n: usize, seed: u64) -> u64 {
    let mut rng = Rng::new(seed);
    let mut made = BTreeSet::new();
    let mut total = 0;
    let mut bytes = Vec::with_capacity(4_096);
    for index in 0..n {
        let dir = format!(
            "d{:02}/e{:02}/f{}",
            rng.below(16),
            rng.below(16),
            rng.below(8)
        );
        if made.insert(dir.clone()) {
            fs::create_dir_all(root.join(&dir)).expect("create a fixture directory");
        }
        let len = usize::try_from(200 + rng.below(3_801)).expect("a small length");
        bytes.clear();
        bytes.extend_from_slice(format!("note {index}\n").as_bytes());
        while bytes.len() < len {
            let word = rng.next_u64().to_le_bytes();
            bytes.extend(word.iter().map(|b| b'a' + b % 26));
        }
        bytes.truncate(len);
        fs::write(root.join(format!("{dir}/n{index:06}.md")), &bytes).expect("write a fixture");
        total += len as u64;
    }
    total
}

/// Creates a sparse file of `len` zero bytes: no data blocks are written.
pub fn sparse(path: &Path, len: u64) {
    File::create(path)
        .and_then(|file| file.set_len(len))
        .expect("create a sparse file");
}

/// Bytes free for an unprivileged user on the volume holding `path`.
#[must_use]
pub fn free_bytes(path: &Path) -> u64 {
    let stat = rustix::fs::statvfs(path).expect("statvfs");
    stat.f_bavail * stat.f_frsize
}

/// The `:local` connection string for `dir` with cloning off, so a copy
/// to it really moves bytes instead of sharing blocks.
#[must_use]
pub fn copying(dir: &Path) -> String {
    fs::create_dir_all(dir).expect("create the remote directory");
    let dir = dir.to_str().expect("a UTF-8 remote directory");
    format!(":local,no_clone=true:{dir}")
}

/// The `last_seq` of `stream`'s head in the local remote `remote_dir`, or
/// 0 while it has none (or is mid-write).
#[must_use]
pub fn head_last_seq(remote_dir: &Path, stream: StreamId) -> u64 {
    fs::read(remote_dir.join(layout::head(&stream)))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
        .and_then(|head| head["last_seq"].as_u64())
        .unwrap_or(0)
}

/// Every regular file under `dir` with its size.
#[must_use]
pub fn files_under(dir: &Path) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries {
        let entry = entry.expect("a directory entry");
        let meta = entry.metadata().expect("stat an entry");
        if meta.is_dir() {
            out.extend(files_under(&entry.path()));
        } else {
            out.push((entry.path(), meta.len()));
        }
    }
    out
}

/// What `watch` saw of one process and its children.
pub struct Peaks {
    pub status: ExitStatus,
    /// The process's own peak resident size, in bytes.
    pub process: u64,
    /// The largest peak of any direct child (the rclone daemon), in bytes.
    pub children: u64,
    pub elapsed: Duration,
}

/// Samples the resident size of `child` and of its direct children every
/// 50 ms until it exits. Kills it and panics after `limit`.
pub fn watch(mut child: Child, limit: Duration) -> Peaks {
    let started = Instant::now();
    let pid = child.id();
    let mut process = 0;
    let mut children = 0;
    loop {
        if let Some(status) = child.try_wait().expect("poll the child") {
            return Peaks {
                status,
                process,
                children,
                elapsed: started.elapsed(),
            };
        }
        process = process.max(rss(pid));
        for kid in direct_children(pid) {
            children = children.max(rss(kid));
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            panic!("process {pid} still running after {limit:?}");
        }
        thread::sleep(SAMPLE);
    }
}

/// The resident size of `pid` in bytes, from `ps -o rss=`, or 0 when the
/// process is gone.
fn rss(pid: u32) -> u64 {
    Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| text.trim().parse::<u64>().ok())
        .map_or(0, |kib| kib * 1024)
}

fn direct_children(pid: u32) -> Vec<u32> {
    Command::new("pgrep")
        .args(["-P", &pid.to_string()])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|text| {
            text.lines()
                .filter_map(|line| line.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Megabytes, for the printed table.
#[must_use]
pub fn mb(bytes: u64) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64 / MIB as f64;
    value
}
