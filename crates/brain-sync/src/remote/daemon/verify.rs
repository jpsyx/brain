//! Immutable puts on a remote without hashes (plan contract 5.7).
//!
//! A crypt remote shares no hash with a local file, so rclone's `CheckSum`
//! falls back to comparing sizes: different bytes of the same size at an
//! immutable key end `Done` with nothing transferred. On such a remote an
//! immutable `start_put` of a key that is not an object's, and that transferred
//! nothing, is not done yet. The daemon downloads the stored object into the
//! state directory, compares it with the source, and only then reports `Done`,
//! or `Immutable` on a difference. An object's key is never compared: it is the
//! content's SHA-256, so a stored copy already holds the same bytes.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::RcloneDaemon;
use super::rc::IMMUTABLE;
use crate::remote::{JobId, JobState, RemoteError};

/// How long a verdict is kept for polls, as long as rclone keeps a job.
const KEEP: Duration = Duration::from_secs(600);

/// Immutable puts that still need, or have, a byte comparison. Keyed by the
/// put's job id.
#[derive(Debug, Default)]
pub struct Verifier {
    pending: Mutex<HashMap<u64, Pending>>,
}

#[derive(Debug)]
enum Pending {
    /// The put runs. If it ends `Done` without a transfer, compare.
    Put { src: PathBuf, key: String },
    /// The stored object is downloading to `copy`.
    Get {
        src: PathBuf,
        key: String,
        copy: PathBuf,
        job: JobId,
    },
    /// The verdict, reported on every poll.
    Ended(Result<JobState, RemoteError>, Instant),
}

impl Verifier {
    /// Remembers an immutable put to verify when it ends.
    pub fn watch(&self, put: JobId, src: &Path, key: &str) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        pending.retain(|_, entry| !matches!(entry, Pending::Ended(_, at) if at.elapsed() > KEEP));
        pending.insert(
            put.0,
            Pending::Put {
                src: src.to_path_buf(),
                key: key.to_owned(),
            },
        );
    }
}

impl RcloneDaemon {
    /// Whether the v2 root has no hash at all, asked once.
    pub(super) fn hashless(&self) -> Result<bool, RemoteError> {
        if let Some(&known) = self.hashless.get() {
            return Ok(known);
        }
        let info = self.rc_raw("operations/fsinfo", &json!({"fs": self.fs}))?;
        let none = info
            .get("Hashes")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
        Ok(*self.hashless.get_or_init(|| none))
    }

    /// `job()`: rclone's state, held back while a byte comparison runs.
    pub(super) fn verified_job(&self, id: JobId) -> Result<JobState, RemoteError> {
        let mut pending = self
            .verifier
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(entry) = pending.remove(&id.0) else {
            drop(pending);
            return self.rclone_job(id);
        };
        let (state, next) = self.advance(id, entry);
        if let Some(next) = next {
            pending.insert(id.0, next);
        }
        state
    }

    /// Stops a put and any comparison it started.
    pub(super) fn cancel_verification(&self, id: JobId) {
        let entry = self
            .verifier
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id.0);
        if let Some(Pending::Get { copy, job, .. }) = entry {
            let _ = self.call("job/stop", &json!({"jobid": job.0}));
            let _ = std::fs::remove_file(copy);
        }
    }

    /// One poll of a watched put: what to report and what to remember.
    fn advance(
        &self,
        id: JobId,
        entry: Pending,
    ) -> (Result<JobState, RemoteError>, Option<Pending>) {
        match entry {
            Pending::Ended(state, at) => (state.clone(), Some(Pending::Ended(state, at))),
            Pending::Put { src, key } => match self.rclone_job(id) {
                Ok(JobState::Done) => match self.transfers(id) {
                    Ok(0) => self.start_compare(id, src, key),
                    Ok(_) => (Ok(JobState::Done), None),
                    Err(error) => (Err(error), Some(Pending::Put { src, key })),
                },
                Ok(running @ JobState::Running { .. }) => {
                    (Ok(running), Some(Pending::Put { src, key }))
                }
                Err(error @ RemoteError::Unavailable(_)) => {
                    (Err(error), Some(Pending::Put { src, key }))
                }
                ended => (ended, None),
            },
            Pending::Get {
                src,
                key,
                copy,
                job,
            } => match self.rclone_job(job) {
                Ok(JobState::Running { .. }) | Err(RemoteError::Unavailable(_)) => (
                    Ok(JobState::Running {
                        bytes: 0,
                        total: None,
                    }),
                    Some(Pending::Get {
                        src,
                        key,
                        copy,
                        job,
                    }),
                ),
                Ok(JobState::Done) => {
                    let verdict = verdict(&src, &copy, &key);
                    let _ = std::fs::remove_file(&copy);
                    (
                        verdict.clone(),
                        Some(Pending::Ended(verdict, Instant::now())),
                    )
                }
                other => {
                    let _ = std::fs::remove_file(&copy);
                    let failed = Ok(JobState::Failed(format!(
                        "verify {key}: {}",
                        describe(&other)
                    )));
                    (failed.clone(), Some(Pending::Ended(failed, Instant::now())))
                }
            },
        }
    }

    /// Starts downloading the stored object to compare it with `src`.
    fn start_compare(
        &self,
        id: JobId,
        src: PathBuf,
        key: String,
    ) -> (Result<JobState, RemoteError>, Option<Pending>) {
        let copy = self
            .state_dir
            .join(format!("verify-{}-{}", std::process::id(), id.0));
        match self.start_get_into(&key, &copy) {
            Ok(job) => (
                Ok(JobState::Running {
                    bytes: 0,
                    total: None,
                }),
                Some(Pending::Get {
                    src,
                    key,
                    copy,
                    job,
                }),
            ),
            Err(error) => (Err(error), Some(Pending::Put { src, key })),
        }
    }

    /// How many files the job transferred.
    fn transfers(&self, id: JobId) -> Result<u64, RemoteError> {
        let stats = self.rc_raw("core/stats", &json!({"group": format!("job/{}", id.0)}))?;
        Ok(stats.get("transfers").and_then(Value::as_u64).unwrap_or(0))
    }
}

/// `Done` when the files hold the same bytes, `Immutable` when they differ.
fn verdict(src: &Path, copy: &Path, key: &str) -> Result<JobState, RemoteError> {
    match same_bytes(src, copy) {
        Ok(true) => Ok(JobState::Done),
        Ok(false) => Err(RemoteError::Immutable(format!(
            "{key}: {IMMUTABLE}: the stored bytes differ"
        ))),
        Err(error) => Ok(JobState::Failed(format!("verify {key}: {error}"))),
    }
}

fn describe(state: &Result<JobState, RemoteError>) -> String {
    match state {
        Ok(JobState::Failed(text)) => text.clone(),
        Ok(other) => format!("{other:?}"),
        Err(error) => error.to_string(),
    }
}

/// Whether two files hold identical bytes, read in bounded chunks.
fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    let (a, b) = (File::open(a)?, File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (BufReader::new(a), BufReader::new(b));
    let (mut left, mut right) = ([0u8; 8_192], [0u8; 8_192]);
    loop {
        let n = a.read(&mut left)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_compare_by_bytes() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).expect("write");
            path
        };
        let a = write("a", b"immutable content\n");
        let same = write("same", b"immutable content\n");
        let other = write("other", b"other content!!!!\n");
        let short = write("short", b"short\n");
        assert!(same_bytes(&a, &same).expect("compare"));
        assert!(!same_bytes(&a, &other).expect("compare"));
        assert!(!same_bytes(&a, &short).expect("compare"));
    }

    #[test]
    fn a_difference_is_an_immutable_error() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        std::fs::write(&a, b"one").expect("write");
        std::fs::write(&b, b"two").expect("write");
        assert!(matches!(
            verdict(&a, &b, "format.json"),
            Err(RemoteError::Immutable(_))
        ));
        assert_eq!(verdict(&a, &a, "format.json"), Ok(JobState::Done));
    }
}
