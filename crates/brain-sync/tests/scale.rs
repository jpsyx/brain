//! The opt-in scale and performance harness (plan unit M2.8, design 7).
//! Every test is `#[ignore]`: this is the one test file that measures time
//! and asserts on budgets. Run it with
//! `cargo test -p brain-sync --release --test scale -- --ignored --nocapture --test-threads 1`.
//! Each test prints one `scale:` line with what it measured.

mod support;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use brain_sync::remote::daemon::{RcloneDaemon, find_rclone};
use brain_sync::testing::MemoryRemote;
use brain_sync::{Capture, RelPath, Work};
use serde_json::json;
use support::example::{self, Reaper, Space};
use support::join;
use support::measure::{median, ms, time};
use support::replica::{Replica, T0, workspace};
use support::scale::{
    GIB, MIB, copying, files_under, free_bytes, head_last_seq, mb, small_files, sparse, watch,
};

/// Samples per timed operation; the median is checked.
const SAMPLES: usize = 5;
/// How long a fixture may take to publish or download.
const SETTLE: Duration = Duration::from_secs(900);
/// The large file of design 7.
const LARGE: u64 = 4 * GIB;
/// Free disk the large-file tests need: the remote copy and the download.
const LARGE_FREE: u64 = 8 * GIB;
/// The memory budget of design 7 while a 4 GB file syncs.
const MEMORY_BUDGET: u64 = 150 * MIB;

/// A stat-only walk of the whole root, nothing else.
const RECONCILE: Work = Work {
    capture: Capture::Reconcile,
    publish: false,
    discover: false,
    materialize: false,
    confirm_deletes: false,
};
/// Capture of the hinted paths, nothing else.
const HINTS: Work = Work {
    capture: Capture::Hints,
    ..RECONCILE
};
/// What a runner asks for between reconciles: hinted capture, publish and
/// materialize.
const FOLLOW: Work = Work {
    capture: Capture::Hints,
    discover: false,
    ..Work::all()
};

/// A replica on a memory remote, past first contact, holding `n`
/// generated files it has not captured yet.
fn generated(n: usize) -> Replica {
    let mut replica = Replica::new(Box::new(MemoryRemote::new()), workspace(8), "hw-scale");
    replica.sync();
    small_files(&replica.root(), n, 0x5ca1e);
    replica
}

/// Captures every file of a fresh `n`-file workspace in one reconcile
/// pass and returns the replica and how long the pass took.
fn first_capture(n: usize) -> (Replica, Duration) {
    let mut replica = generated(n);
    let (took, report) = time(|| replica.engine.step(&RECONCILE).expect("a capture step"));
    assert_eq!(report.hashed, n, "every file is read once");
    (replica, took)
}

/// Captures and publishes an `n`-file workspace, then times reconcile
/// passes over the unchanged tree.
fn reconcile_unchanged(n: usize, budget: Duration) {
    let (mut replica, _) = first_capture(n);
    replica
        .engine
        .run_until_settled(&Work::all(), SETTLE)
        .expect("the fixture publishes");
    let mut samples = Vec::new();
    for _ in 0..SAMPLES {
        let (took, report) = time(|| replica.engine.step(&RECONCILE).expect("a reconcile"));
        assert_eq!(report.hashed, 0, "an unchanged tree reads no file");
        assert_eq!(report.captured, 0, "an unchanged tree records nothing");
        samples.push(took);
    }
    let all: Vec<u128> = samples.iter().map(|took| ms(*took)).collect();
    let middle = median(samples);
    println!(
        "scale: reconcile {n} unchanged files: median {} ms, samples {all:?} ms, budget {} ms",
        ms(middle),
        ms(budget)
    );
    assert!(middle < budget, "reconcile of {n} files took {middle:?}");
}

#[test]
#[ignore = "opt-in scale harness"]
fn reconcile_10k_unchanged_files() {
    reconcile_unchanged(10_000, Duration::from_millis(100));
}

#[test]
#[ignore = "opt-in scale harness"]
fn reconcile_100k_unchanged_files() {
    reconcile_unchanged(100_000, Duration::from_secs(1));
}

#[test]
#[ignore = "opt-in scale harness"]
fn first_capture_of_100k_files() {
    let n = 100_000;
    let (replica, took) = first_capture(n);
    let revisions = replica.engine.ledger().outbox().expect("the outbox").len();
    println!(
        "scale: first capture of {n} files: {} ms ({} us per file), {revisions} revisions",
        ms(took),
        took.as_micros() / n as u128
    );
}

#[test]
#[ignore = "opt-in scale harness"]
fn join_5k_files() {
    let (one, five) = (join::on_memory(1_000), join::on_memory(5_000));
    println!(
        "scale: join on a memory remote: 1,000 files {} ms, 5,000 files {} ms ({:.1}x)",
        ms(one),
        ms(five),
        five.as_secs_f64() / one.as_secs_f64()
    );
}

#[test]
#[ignore = "opt-in scale harness"]
fn join_11k_files() {
    let took = join::on_memory(11_000);
    println!(
        "scale: join 11,000 files on a memory remote: {} ms",
        ms(took)
    );
    assert!(took < Duration::from_secs(300), "joining took {took:?}");
}

#[test]
#[ignore = "opt-in scale harness"]
fn join_11k_files_through_the_daemon() {
    let Some(took) = join::through_a_daemon(11_000) else {
        return;
    };
    println!(
        "scale: join 11,000 files through a local daemon: {} ms",
        ms(took)
    );
    assert!(took < Duration::from_secs(300), "joining took {took:?}");
}

/// Times `SAMPLES` one-file edits of `path` on `replica`: a hinted capture
/// and resolve, nothing else. A first, untimed edit warms the path.
fn edit_samples(replica: &mut Replica, path: &str) -> Vec<Duration> {
    let rel = RelPath::new(path).expect("a valid path");
    let mut samples = Vec::new();
    for round in 0..=SAMPLES {
        let mtime = T0 + 1_000_000_000 + i64::try_from(round).expect("a round") * 1_000;
        replica.write(path, &format!("an edit, round {round}\n"), mtime);
        replica
            .engine
            .hint(std::slice::from_ref(&rel))
            .expect("a hint");
        let (took, report) = time(|| replica.engine.step(&HINTS).expect("an edit step"));
        assert_eq!(
            (report.captured, report.hashed),
            (1, 1),
            "one file captured"
        );
        if round > 0 {
            samples.push(took);
        }
    }
    samples
}

#[test]
#[ignore = "opt-in scale harness"]
fn small_edit_with_50k_revisions_of_history() {
    let revisions = 50_000;
    let mut empty = Replica::new(Box::new(MemoryRemote::new()), workspace(8), "hw-empty");
    empty.sync();
    let baseline = edit_samples(&mut empty, "notes/edit.md");

    let remote = MemoryRemote::new();
    let paths = support::history::publish(&remote, revisions, 100, T0);
    let mut busy = Replica::new(Box::new(remote), workspace(8), "hw-history");
    let (joined, report) = time(|| {
        busy.engine
            .run_until_settled(&Work::all(), SETTLE)
            .expect("the history is discovered")
    });
    assert_eq!(report.discovered, revisions);
    assert!(busy.read(&paths[0]).is_some(), "the winners are installed");
    let loaded = edit_samples(&mut busy, &paths[0]);

    let (base, load) = (median(baseline.clone()), median(loaded.clone()));
    println!(
        "scale: one-file edit, empty ledger: median {:.2} ms {baseline:?}; \
         {revisions} revisions: median {:.2} ms {loaded:?}; joining took {} ms",
        base.as_secs_f64() * 1e3,
        load.as_secs_f64() * 1e3,
        ms(joined)
    );
    assert!(load < base * 2, "{load:?} is not under twice {base:?}");
    assert!(load < Duration::from_millis(50), "{load:?} is over 50 ms");
}

/// True, after a skip line, unless rclone is installed and the volume
/// holding `dir` has room for the large-file tests.
fn large_file_room(dir: &Path) -> bool {
    if find_rclone().is_none() {
        eprintln!("skipping: rclone not on PATH");
        return false;
    }
    let free = free_bytes(dir);
    if free < LARGE_FREE {
        eprintln!(
            "skipping: {:.1} GB free, the 4 GB tests need 8 GB",
            mb(free) / 1024.0
        );
        return false;
    }
    true
}

/// Runs the example with `--once` on `space` and returns what it used.
fn run_example(dir: &Path, space: &Space, remote: &Path, name: &str) -> support::scale::Peaks {
    let log = dir.join(format!("{name}.log"));
    let child = example::spawn_once(space, remote, &dir.join("home"), &log);
    let peaks = watch(child, Duration::from_secs(600));
    assert!(
        peaks.status.success(),
        "the {name} example failed: {}\n{}",
        peaks.status,
        fs::read_to_string(&log).unwrap_or_default()
    );
    peaks
}

#[test]
#[ignore = "opt-in scale harness"]
fn a_4gb_file_syncs_within_memory() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    if !large_file_room(dir.path()) {
        return;
    }
    let _reaper = Reaper(dir.path());
    fs::create_dir_all(dir.path().join("home")).expect("a scratch home");
    let remote_dir = dir.path().join("remote");
    let remote = copying(&remote_dir);
    let a = Space::new(dir.path(), "a");
    sparse(&a.root.join("large.bin"), LARGE);

    let up = run_example(dir.path(), &a, Path::new(&remote), "upload");
    let objects = files_under(&remote_dir.join("objects"));
    let (object, _) = objects
        .iter()
        .find(|(_, len)| *len == LARGE)
        .unwrap_or_else(|| panic!("the remote holds the large object: {objects:?}"));
    // A clone of the sparse file would allocate nothing.
    let allocated = fs::metadata(object).expect("stat the object").blocks() * 512;
    assert!(allocated >= LARGE / 2, "the bytes were really copied");

    let b = Space::new(dir.path(), "b");
    let down = run_example(dir.path(), &b, Path::new(&remote), "download");
    let got = fs::metadata(b.root.join("large.bin")).expect("the large file arrived");
    assert_eq!(got.len(), LARGE);

    println!(
        "scale: 4 GB upload: {} ms, example peak {:.1} MB, daemon peak {:.1} MB",
        ms(up.elapsed),
        mb(up.process),
        mb(up.children)
    );
    println!(
        "scale: 4 GB download: {} ms, example peak {:.1} MB, daemon peak {:.1} MB",
        ms(down.elapsed),
        mb(down.process),
        mb(down.children)
    );
    assert!(
        up.process < MEMORY_BUDGET,
        "upload peak {} bytes",
        up.process
    );
    assert!(
        down.process < MEMORY_BUDGET,
        "download peak {} bytes",
        down.process
    );
}

/// A replica whose remote is a daemon on `remote_dir`, past first contact.
fn daemon_replica(daemon: RcloneDaemon) -> Replica {
    let mut replica = Replica::new(Box::new(daemon), workspace(9), "hw-daemon");
    replica.sync();
    replica
}

/// Steps with `FOLLOW` until the head lists sequence `seq`, and returns
/// the last report.
fn until_head(replica: &mut Replica, remote_dir: &Path, seq: u64) -> brain_sync::StepReport {
    let deadline = Instant::now() + Duration::from_secs(60);
    let stream = replica.engine.ledger().stream();
    loop {
        let report = replica.engine.step(&FOLLOW).expect("a step");
        if head_last_seq(remote_dir, stream) >= seq {
            return report;
        }
        assert!(Instant::now() < deadline, "sequence {seq} never published");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "opt-in scale harness"]
fn a_small_edit_lands_while_4gb_is_in_flight() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    if !large_file_room(dir.path()) {
        return;
    }
    let remote_dir = dir.path().join("remote");
    let daemon = support::local_copying_daemon(&remote_dir, &dir.path().join("daemon"))
        .expect("rclone is on PATH");
    daemon
        .rc_raw("core/bwlimit", &json!({"rate": "2M"}))
        .expect("throttle the daemon");
    let mut replica = daemon_replica(daemon);
    sparse(&replica.root().join("large.bin"), LARGE);

    let deadline = Instant::now() + Duration::from_secs(120);
    let mut pass = Work::all();
    loop {
        let report = replica.engine.step(&pass).expect("a step");
        pass = FOLLOW;
        let started = report
            .transfers
            .iter()
            .any(|job| job.upload && job.total == Some(LARGE) && job.bytes > 0);
        if started {
            break;
        }
        assert!(Instant::now() < deadline, "the large upload never started");
        thread::sleep(Duration::from_millis(10));
    }

    replica.write("small.md", &"a small edit\n".repeat(80), T0);
    replica
        .engine
        .hint(&[RelPath::new("small.md").expect("a valid path")])
        .expect("a hint");
    let captured = Instant::now();
    let report = replica.engine.step(&FOLLOW).expect("the capture step");
    assert_eq!(report.captured, 1, "the small edit is captured");
    let landed = until_head(&mut replica, &remote_dir, 1);
    let took = captured.elapsed();
    let large = landed
        .transfers
        .iter()
        .find(|job| job.upload && job.total == Some(LARGE))
        .expect("the large upload is still in flight");
    println!(
        "scale: small edit while 4 GB in flight: capture to head {} ms, large upload at {:.1} MB",
        ms(took),
        mb(large.bytes)
    );
    replica.engine.shutdown();
    assert!(
        took < Duration::from_secs(3),
        "the small edit took {took:?}"
    );
}

#[test]
#[ignore = "opt-in scale harness"]
fn publish_latency_local() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    let remote_dir = dir.path().join("remote");
    let Some(daemon) = support::local_daemon(&remote_dir, &dir.path().join("daemon")) else {
        return;
    };
    let mut replica = daemon_replica(daemon);
    let mut samples = Vec::new();
    for round in 0..SAMPLES {
        let path = format!("notes/n{round}.md");
        replica.write(&path, &format!("note {round}\n"), T0);
        replica
            .engine
            .hint(&[RelPath::new(&path).expect("a valid path")])
            .expect("a hint");
        let (took, _) = time(|| until_head(&mut replica, &remote_dir, round as u64 + 1));
        samples.push(took);
    }
    let all: Vec<u128> = samples.iter().map(|took| ms(*took)).collect();
    println!(
        "scale: publish latency, local daemon: median {} ms, samples {all:?} ms",
        ms(median(samples))
    );
}
