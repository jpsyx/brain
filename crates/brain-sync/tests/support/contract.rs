//! What every `Remote` must do (plan contract 5.6). The single statement of the
//! transport's behavior: the in-memory remote, the rclone daemon on a local
//! directory and the daemon on real B2 all run this same check.
//!
//! It runs against real remotes with real timing. Jobs are polled until they
//! end, with a liveness limit, and nothing asserts on elapsed time. It expects
//! an empty remote and leaves the keys it wrote behind.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use brain_sync::layout;
use brain_sync::remote::{JobId, JobState, PutMode, Remote, RemoteError};
use brain_sync::{Digest, StreamId};
use sha2::{Digest as _, Sha256};

/// How long a single job may run before the check calls the remote stuck.
const LIVENESS: Duration = Duration::from_secs(60);
/// The first poll comes soon; later ones back off, so a slow real remote is
/// not polled in a tight loop.
const FIRST_POLL: Duration = Duration::from_millis(10);
const MAX_POLL: Duration = Duration::from_millis(100);
/// A fixed modification time, so check 6 can move it by exactly one second.
const MTIME_MS: i64 = 1_763_500_000_000;

/// Runs every check of contract 5.6, in order, on an empty `remote`. `scratch`
/// is an empty local directory the check may fill.
pub fn check(remote: &dyn Remote, scratch: &Path) {
    let files = Scratch::new(scratch);
    let head = layout::head(&StreamId(uuid::Uuid::new_v4()));

    missing_prefix_lists_empty(remote);
    overwrite_put_stats_and_reads_back(remote, &files, &head);
    list_is_one_level_of_one_prefix(remote, &files, &head);
    listing_job_names_one_level_of_one_prefix(remote, &head);
    immutable_put_refuses_different_bytes(remote, &files);
    let names = put_objects_uploads_exactly_the_named_files(remote, &files);
    get_objects_downloads_the_named_objects_it_holds(remote, &files, &names);
    overwrite_moves_the_modification_time(remote, &files, &head);
    delete_is_idempotent(remote, &head);
    get_of_a_missing_key_fails(remote, &files);
    generation_is_stable(remote);
}

/// 1. `list` of a prefix that does not exist is empty.
fn missing_prefix_lists_empty(remote: &dyn Remote) {
    let entries = remote
        .list("no-such-prefix")
        .expect("list a missing prefix");
    assert!(
        entries.is_empty(),
        "check 1: expected nothing, got {entries:?}"
    );
}

/// 2. An `Overwrite` put, then `stat`, returns the size. A get returns
///    identical bytes.
fn overwrite_put_stats_and_reads_back(remote: &dyn Remote, files: &Scratch, head: &str) {
    let src = files.write("head-1.json", b"{\"last_seq\":1}\n", MTIME_MS);
    finish(remote, remote.start_put(&src, head, PutMode::Overwrite)).expect("check 2: put");
    let entry = remote
        .stat(head)
        .expect("check 2: stat")
        .expect("check 2: the head exists");
    assert_eq!(entry.key, head, "check 2: stat names the key");
    assert_eq!(entry.size, 15, "check 2: stat reports the size");
    assert_eq!(
        get(remote, files, head),
        b"{\"last_seq\":1}\n",
        "check 2: get"
    );
}

/// 3. `list("heads")` returns the key just written under `heads/` and nothing
///    from other prefixes, nor from deeper levels.
fn list_is_one_level_of_one_prefix(remote: &dyn Remote, files: &Scratch, head: &str) {
    let decoy = files.write("decoy.json", b"{}\n", MTIME_MS);
    for key in ["headsx/decoy.json", "heads/nested/decoy.json", "decoy.json"] {
        finish(remote, remote.start_put(&decoy, key, PutMode::Overwrite)).expect("check 3: decoy");
    }
    let keys: Vec<String> = remote
        .list("heads")
        .expect("check 3: list")
        .into_iter()
        .map(|entry| entry.key)
        .collect();
    assert_eq!(keys, vec![head.to_owned()], "check 3: list(\"heads\")");
}

/// 11. A listing job names what `list` lists: one level of one prefix, the
///     keys of check 3's decoys left out. A missing prefix names nothing
///     (M7.5).
fn listing_job_names_one_level_of_one_prefix(remote: &dyn Remote, head: &str) {
    assert_eq!(
        listed_names(remote, "heads"),
        vec![head.to_owned()],
        "check 11: the names under heads/"
    );
    assert_eq!(
        listed_names(remote, "no-such-prefix"),
        Vec::<String>::new(),
        "check 11: a missing prefix"
    );
}

/// The names a listing job of `prefix` found, sorted.
fn listed_names(remote: &dyn Remote, prefix: &str) -> Vec<String> {
    let job = remote
        .start_list_names(prefix)
        .expect("check 11: start a listing");
    let ended = finish(remote, Ok(job)).expect("check 11: the listing ends");
    assert_eq!(ended, JobState::Done, "check 11: listing {prefix}");
    let mut names = Vec::new();
    remote
        .listed_names(job, &mut |name| names.push(name.to_owned()))
        .expect("check 11: read the listing");
    names.sort();
    names
}

/// 4. An `Immutable` put of a new key succeeds. The same bytes again succeed.
///    Different bytes end as `RemoteError::Immutable` and the stored bytes are
///    unchanged. The key is not an object's: a remote without hashes does not
///    compare an object's bytes (contract 5.7), so this check uses the format
///    document, which is verified there.
fn immutable_put_refuses_different_bytes(remote: &dyn Remote, files: &Scratch) {
    let original = b"immutable content\n";
    let key = layout::FORMAT;
    let first = files.write("immutable-a", original, MTIME_MS);
    let other = files.write("immutable-b", b"other content!!!!\n", MTIME_MS);

    finish(remote, remote.start_put(&first, key, PutMode::Immutable)).expect("check 4: new key");
    finish(remote, remote.start_put(&first, key, PutMode::Immutable))
        .expect("check 4: the same bytes again");
    let refused = finish(remote, remote.start_put(&other, key, PutMode::Immutable));
    assert!(
        matches!(refused, Err(RemoteError::Immutable(_))),
        "check 4: different bytes must end as Immutable, got {refused:?}"
    );
    assert_eq!(
        get(remote, files, key),
        original,
        "check 4: stored bytes unchanged"
    );
}

/// 5. `start_put_objects` with no names uploads nothing. With two of three
///    staged files it uploads exactly those two to `objects/<name>`. Running it
///    again succeeds.
fn put_objects_uploads_exactly_the_named_files(
    remote: &dyn Remote,
    files: &Scratch,
) -> Vec<String> {
    let staging = files.dir("staging-objects");
    let mut names = Vec::new();
    for content in [&b"object one\n"[..], b"object two\n", b"object three\n"] {
        let key = layout::object(&sha256(content));
        let name = key
            .strip_prefix("objects/")
            .expect("an object key")
            .to_owned();
        write_file(&staging.join(&name), content, MTIME_MS);
        names.push(name);
    }
    let chosen = &names[..2];

    finish(remote, remote.start_put_objects(&staging, &[])).expect("check 5: no names");
    for name in &names {
        let key = format!("objects/{name}");
        assert!(
            remote.stat(&key).expect("check 5: stat").is_none(),
            "check 5: an empty name list uploads nothing, but {key} exists"
        );
    }

    finish(remote, remote.start_put_objects(&staging, chosen)).expect("check 5: put objects");
    for name in chosen {
        let key = format!("objects/{name}");
        assert!(
            remote.stat(&key).expect("check 5: stat").is_some(),
            "check 5: {key} uploaded"
        );
    }
    let skipped = format!("objects/{}", names[2]);
    assert!(
        remote.stat(&skipped).expect("check 5: stat").is_none(),
        "check 5: {skipped} not uploaded"
    );

    finish(remote, remote.start_put_objects(&staging, chosen)).expect("check 5: again");
    names
}

/// 10. `start_get_objects` with no names downloads nothing. With the three
///     names of check 5, two of which the remote holds, it delivers exactly
///     those two to `<dest>/<name>` with their bytes, skips the third, and
///     ends `Done`.
fn get_objects_downloads_the_named_objects_it_holds(
    remote: &dyn Remote,
    files: &Scratch,
    names: &[String],
) {
    let dest = files.dir("got-objects");
    let ended = finish(remote, remote.start_get_objects(&dest, &[]));
    assert_eq!(ended, Ok(JobState::Done), "check 10: no names");
    assert!(
        fs::read_dir(&dest)
            .expect("check 10: list")
            .next()
            .is_none(),
        "check 10: an empty name list downloads nothing"
    );

    let ended = finish(remote, remote.start_get_objects(&dest, names));
    assert_eq!(ended, Ok(JobState::Done), "check 10: get objects");
    for (name, content) in names.iter().zip([&b"object one\n"[..], b"object two\n"]) {
        assert_eq!(
            fs::read(dest.join(name)).expect("check 10: a delivered object"),
            content,
            "check 10: {name} holds its bytes"
        );
    }
    assert!(
        !dest.join(&names[2]).exists(),
        "check 10: a missing object is not created"
    );
}

/// 6. Overwriting a head with a file whose modification time is one second
///    later changes the entry's `mod_time_ms`. Overwriting it again with
///    different bytes of the same size and time replaces the bytes.
fn overwrite_moves_the_modification_time(remote: &dyn Remote, files: &Scratch, head: &str) {
    let before = remote
        .stat(head)
        .expect("check 6: stat")
        .expect("check 6: head")
        .mod_time_ms;
    let src = files.write("head-2.json", b"{\"last_seq\":2}\n", MTIME_MS + 1_000);
    finish(remote, remote.start_put(&src, head, PutMode::Overwrite)).expect("check 6: put");
    let after = remote
        .stat(head)
        .expect("check 6: stat")
        .expect("check 6: head")
        .mod_time_ms;
    assert!(
        after > before,
        "check 6: mod_time_ms {before} must move later, got {after}"
    );

    let same_stat = files.write("head-3.json", b"{\"last_seq\":3}\n", MTIME_MS + 1_000);
    finish(
        remote,
        remote.start_put(&same_stat, head, PutMode::Overwrite),
    )
    .expect("check 6: put with the same size and time");
    assert_eq!(
        get(remote, files, head),
        b"{\"last_seq\":3}\n",
        "check 6: an overwrite replaces bytes even when size and time match"
    );
}

/// 7. `delete`, then `stat`, returns `None`. Deleting again succeeds.
fn delete_is_idempotent(remote: &dyn Remote, head: &str) {
    remote.delete(head).expect("check 7: delete");
    assert!(
        remote.stat(head).expect("check 7: stat").is_none(),
        "check 7: gone after delete"
    );
    remote.delete(head).expect("check 7: delete again");
}

/// 8. A get of a missing key ends `Failed`.
fn get_of_a_missing_key_fails(remote: &dyn Remote, files: &Scratch) {
    let dest = files.root.join("got/missing");
    let ended = finish(remote, remote.start_get("no-such-prefix/missing", &dest));
    assert!(
        matches!(ended, Ok(JobState::Failed(_))),
        "check 8: a get of a missing key must end Failed, got {ended:?}"
    );
}

/// 9. `generation()` returns the same value twice.
fn generation_is_stable(remote: &dyn Remote) {
    let first = remote.generation().expect("check 9: generation");
    let second = remote.generation().expect("check 9: generation again");
    assert_eq!(first, second, "check 9: generation is stable");
}

/// Polls a started job until it ends. `Ok(Done)`, `Ok(Failed(_))`, or the
/// error the job ended with. Panics when the job outlives `LIVENESS`.
fn finish(
    remote: &dyn Remote,
    started: Result<JobId, RemoteError>,
) -> Result<JobState, RemoteError> {
    let id = started?;
    let deadline = Instant::now() + LIVENESS;
    let mut pause = FIRST_POLL;
    loop {
        match remote.job(id)? {
            JobState::Running { .. } => {
                assert!(
                    Instant::now() < deadline,
                    "job {id:?} still running after {LIVENESS:?}"
                );
                thread::sleep(pause);
                pause = (pause * 2).min(MAX_POLL);
            }
            JobState::Failed(text) => return Ok(JobState::Failed(text)),
            JobState::Done => return Ok(JobState::Done),
        }
    }
}

/// Downloads `key` into the scratch directory and returns its bytes.
fn get(remote: &dyn Remote, files: &Scratch, key: &str) -> Vec<u8> {
    let dest = files.root.join("got").join(key);
    let ended = finish(remote, remote.start_get(key, &dest)).expect("get");
    assert_eq!(ended, JobState::Done, "get of {key}");
    let bytes = fs::read(&dest).expect("read the downloaded file");
    fs::remove_file(&dest).expect("clear the download");
    bytes
}

fn sha256(bytes: &[u8]) -> Digest {
    Digest(Sha256::digest(bytes).into())
}

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn write(&self, name: &str, content: &[u8], mtime_ms: i64) -> PathBuf {
        let path = self.root.join("src").join(name);
        write_file(&path, content, mtime_ms);
        path
    }

    fn dir(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        fs::create_dir_all(&path).expect("create a scratch directory");
        path
    }
}

fn write_file(path: &Path, content: &[u8], mtime_ms: i64) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("create parents");
    fs::write(path, content).expect("write a scratch file");
    let at = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(mtime_ms).expect("a positive mtime"));
    File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(at))
        .expect("set the modification time");
}
