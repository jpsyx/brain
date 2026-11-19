//! The rclone daemon on real B2 (plan unit M1.8, design 4.8, 7, Appendix C).
//!
//! Every test is `#[ignore]`: run them with
//! `cargo test -p brain-sync --test b2 -- --ignored --nocapture --test-threads 1`.
//! Each skips with a note when `.env` at the worktree root or `rclone` is
//! missing. Each writes only under `sync-engine-tests/<run uuid>/` of the
//! nonproduction bucket and purges it at the end, also after a failure. This is
//! the opt-in harness: it prints timings and asserts on behavior only.

mod support;

use std::fs;

use brain_sync::remote::daemon::RcloneDaemon;
use brain_sync::remote::{JobId, PutMode, Remote};
use brain_sync::{StreamId, layout};
use serde_json::{Value, json};
use support::b2::{B2Run, Mode, TEST_PREFIX, job_stats};
use support::measure::{content, done, sha256, stage_object};

const KB: usize = 1_024;
const MTIME_MS: i64 = 1_763_500_000_000;

fn contract(mode: Mode) {
    let Some(run) = B2Run::new() else { return };
    let daemon = run.daemon(mode, "contract");
    support::contract::check(&daemon, &run.scratch("contract"));
}

#[test]
#[ignore = "real B2: needs .env at the worktree root"]
fn contract_on_b2_plain() {
    contract(Mode::Plain);
}

#[test]
#[ignore = "real B2: needs .env at the worktree root"]
fn contract_on_b2_crypt() {
    contract(Mode::Crypt);
}

/// Bytes the job transferred, from its `core/stats` group.
fn transferred(daemon: &RcloneDaemon, job: JobId) -> u64 {
    job_stats(daemon, job)["bytes"].as_u64().unwrap_or(0)
}

/// Waits for a started job, which must end `Done`, and returns its bytes.
fn put_bytes(daemon: &RcloneDaemon, started: Result<JobId, brain_sync::RemoteError>) -> u64 {
    let job = started.expect("start a put");
    done(daemon, Ok(job), "the put");
    transferred(daemon, job)
}

#[test]
#[ignore = "real B2: needs .env at the worktree root"]
fn reputting_an_identical_object_transfers_nothing() {
    let Some(run) = B2Run::new() else { return };
    for mode in Mode::BOTH {
        let daemon = run.daemon(mode, "reput");
        let staging = run.scratch(&format!("{}-staging", mode.name()));
        let blob = content(&format!("reput-{}", mode.name()), 4 * KB);
        let name = stage_object(&staging, &blob);
        let names = [name.clone()];

        let first = put_bytes(&daemon, daemon.start_put_objects(&staging, &names));
        let again = put_bytes(&daemon, daemon.start_put_objects(&staging, &names));
        eprintln!(
            "{}: put_objects bytes first {first}, again {again}",
            mode.name()
        );
        assert!(
            first > 0,
            "{}: the first put transfers the blob",
            mode.name()
        );
        assert_eq!(
            again,
            0,
            "{}: the same blob again transfers nothing",
            mode.name()
        );

        let src = staging.join(&name);
        let key = format!("segments-check/{name}");
        let first = put_bytes(&daemon, daemon.start_put(&src, &key, PutMode::Immutable));
        let again = put_bytes(&daemon, daemon.start_put(&src, &key, PutMode::Immutable));
        eprintln!(
            "{}: immutable put bytes first {first}, again {again}",
            mode.name()
        );
        assert!(
            first > 0,
            "{}: the first immutable put transfers",
            mode.name()
        );
        assert_eq!(
            again,
            0,
            "{}: the same bytes again transfer nothing",
            mode.name()
        );
    }
}

/// Writes `bytes` to a scratch file with the modification time `mtime_ms`.
fn scratch_file(
    dir: &std::path::Path,
    name: &str,
    bytes: &[u8],
    mtime_ms: i64,
) -> std::path::PathBuf {
    let path = dir.join(name);
    fs::write(&path, bytes).expect("write a scratch file");
    let at = std::time::SystemTime::UNIX_EPOCH
        + std::time::Duration::from_millis(u64::try_from(mtime_ms).expect("positive"));
    fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(at))
        .expect("set the modification time");
    path
}

#[test]
#[ignore = "real B2: needs .env at the worktree root"]
fn a_head_overwrite_changes_the_listed_mod_time() {
    let Some(run) = B2Run::new() else { return };
    for mode in Mode::BOTH {
        let daemon = run.daemon(mode, "head");
        let dir = run.scratch(&format!("{}-head", mode.name()));
        let head = layout::head(&StreamId(uuid::Uuid::new_v4()));
        let listed = |daemon: &RcloneDaemon| {
            let entries = daemon.list("heads").expect("list heads");
            assert_eq!(entries.len(), 1, "{}: one head", mode.name());
            entries[0].mod_time_ms
        };

        let first = scratch_file(&dir, "head-1", b"{\"last_seq\":1}\n", MTIME_MS);
        done(
            &daemon,
            daemon.start_put(&first, &head, PutMode::Overwrite),
            "head put",
        );
        let before = listed(&daemon);
        let second = scratch_file(&dir, "head-2", b"{\"last_seq\":2}\n", MTIME_MS + 1_000);
        done(
            &daemon,
            daemon.start_put(&second, &head, PutMode::Overwrite),
            "head put",
        );
        let after = listed(&daemon);
        eprintln!("{}: listed mod_time_ms {before} then {after}", mode.name());
        assert_ne!(before, after, "{}: the listed time moves", mode.name());
        assert_eq!(
            after,
            MTIME_MS + 1_000,
            "{}: the source's time",
            mode.name()
        );
    }
}

/// Starts an rc call as a job and returns its id.
fn rc_job(daemon: &RcloneDaemon, command: &str, mut body: Value) -> JobId {
    body["_async"] = Value::Bool(true);
    let reply = daemon.rc_raw(command, &body).expect("start an rc job");
    JobId(reply["jobid"].as_u64().expect("a jobid"))
}

/// The legacy copy of contract 5.7, which the trait gains in M6:
/// `operations/copyfile` from the legacy root to the v2 root, immutably.
fn start_copy_from_legacy(
    run: &B2Run,
    mode: Mode,
    daemon: &RcloneDaemon,
    legacy_key: &str,
    key: &str,
) -> JobId {
    rc_job(
        daemon,
        "operations/copyfile",
        json!({
            "srcFs": run.legacy_fs(mode), "srcRemote": legacy_key,
            "dstFs": run.fs(mode), "dstRemote": key,
            "_config": {"Immutable": true, "CheckSum": true, "NoUpdateModTime": true},
        }),
    )
}

#[test]
#[ignore = "real B2: needs .env at the worktree root"]
fn legacy_copy_is_server_side() {
    let Some(run) = B2Run::new() else { return };
    for mode in Mode::BOTH {
        let daemon = run.daemon(mode, "legacy");
        let dir = run.scratch(&format!("{}-legacy", mode.name()));
        let bytes = content(&format!("legacy-{}", mode.name()), 16 * KB * KB);
        let size = bytes.len() as u64;
        let src = scratch_file(&dir, "big.bin", &bytes, MTIME_MS);
        let legacy_key = "notes/big.bin";
        let upload = rc_job(
            &daemon,
            "operations/copyfile",
            json!({"srcFs": dir.to_str().expect("UTF-8"), "srcRemote": "big.bin",
                   "dstFs": run.legacy_fs(mode), "dstRemote": legacy_key}),
        );
        done(&daemon, Ok(upload), "upload the legacy object");
        drop(src);

        let listed = daemon
            .rc_raw(
                "operations/list",
                &json!({"fs": run.legacy_fs(mode), "remote": "notes",
                        "opt": {"recurse": true, "filesOnly": true, "showHash": true, "hashTypes": ["sha1"]}}),
            )
            .expect("list the legacy tree");
        let item = &listed["list"][0];
        let sha1 = item
            .pointer("/Hashes/sha1")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        eprintln!(
            "{}: legacy listing carries SHA-1: {}",
            mode.name(),
            sha1.is_some()
        );
        assert_eq!(
            item["Size"].as_u64(),
            Some(size),
            "{}: listed size",
            mode.name()
        );

        let key = layout::object(&sha256(&bytes));
        let job = start_copy_from_legacy(&run, mode, &daemon, legacy_key, &key);
        done(&daemon, Ok(job), "copy from legacy");
        let stats = job_stats(&daemon, job);
        eprintln!(
            "{}: copy stats serverSideCopies {}, serverSideCopyBytes {}, bytes {}",
            mode.name(),
            stats["serverSideCopies"],
            stats["serverSideCopyBytes"],
            stats["bytes"]
        );
        let tag = mode.name();
        assert_eq!(
            stats["serverSideCopies"].as_u64(),
            Some(1),
            "{tag}: server side"
        );
        assert_eq!(
            stats["serverSideCopyBytes"].as_u64(),
            Some(size),
            "{tag}: every byte copied server side"
        );
        // rclone 1.76 counts server-side bytes in `bytes` as well, so nothing
        // went through this machine when the two agree.
        assert_eq!(
            stats["bytes"], stats["serverSideCopyBytes"],
            "{tag}: no bytes transferred through the daemon"
        );
        let copied = daemon
            .stat(&key)
            .expect("stat the copy")
            .expect("the copy exists");
        assert_eq!(copied.size, size, "{}: the copy's size", mode.name());
    }
}

#[test]
#[ignore = "real B2: needs .env at the worktree root"]
fn measure() {
    let Some(run) = B2Run::new() else { return };
    let Some(store) = B2Run::new() else { return };
    let plain = support::b2_measure::run_all(&run, &store, Mode::Plain);
    let crypt = support::b2_measure::run_all(&run, &store, Mode::Crypt);
    support::b2_measure::report(&plain, &crypt);
}

/// Run alone after the others: nothing any run wrote is left in the bucket.
#[test]
#[ignore = "real B2: needs .env at the worktree root"]
fn nothing_is_left_under_the_test_prefix() {
    let Some(run) = B2Run::new() else { return };
    let left = run.leftovers(TEST_PREFIX).expect("list the test prefix");
    eprintln!("object versions under {TEST_PREFIX}/: {}", left.len());
    assert!(left.is_empty(), "{} object versions left", left.len());
}
