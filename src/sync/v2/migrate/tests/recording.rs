//! A remote that records each write it starts, with the kept copy and the
//! legacy manifest as they were at that moment, so a test can check the
//! order of a raise's writes (M7.6 B3).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use brain_sync::remote::{JobId, JobState, PutMode, Remote, RemoteEntry, RemoteError};
use brain_sync::testing::MemoryRemote;

use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST};

/// One write a `Recording` remote started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Written {
    /// `legacy:<key>` in the legacy tree, the store key otherwise.
    pub(super) key: String,
    /// The kept copy's bytes when the write started.
    pub(super) kept: Option<Vec<u8>>,
    /// The legacy remote manifest's bytes when the write started.
    pub(super) manifest: Vec<u8>,
}

pub(super) struct Recording {
    inner: MemoryRemote,
    kept: PathBuf,
    writes: Arc<Mutex<Vec<Written>>>,
    fail_raise: bool,
}

impl Recording {
    /// Records the writes made to `inner` by a runner whose state
    /// directory is `state`.
    pub(super) fn new(inner: &MemoryRemote, state: &Path) -> Self {
        Self {
            inner: inner.clone(),
            kept: state.join(LEGACY_MANIFEST),
            writes: Arc::default(),
            fail_raise: false,
        }
    }

    /// Refuses every write to the legacy tree, as an unreachable bucket
    /// would.
    pub(super) const fn failing_raise(mut self) -> Self {
        self.fail_raise = true;
        self
    }

    pub(super) fn writes(&self) -> Vec<Written> {
        self.writes.lock().expect("the log").clone()
    }

    fn record(&self, key: String) {
        let written = Written {
            key,
            kept: std::fs::read(&self.kept).ok(),
            manifest: self
                .inner
                .legacy()
                .get(WORKSPACE_MANIFEST)
                .cloned()
                .unwrap_or_default(),
        };
        self.writes.lock().expect("the log").push(written);
    }
}

impl Remote for Recording {
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, RemoteError> {
        Remote::list(&self.inner, prefix)
    }
    fn stat(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        Remote::stat(&self.inner, key)
    }
    fn delete(&self, key: &str) -> Result<(), RemoteError> {
        self.record(format!("delete {key}"));
        Remote::delete(&self.inner, key)
    }
    fn start_put(&self, src: &Path, key: &str, mode: PutMode) -> Result<JobId, RemoteError> {
        self.record(key.to_owned());
        Remote::start_put(&self.inner, src, key, mode)
    }
    fn start_put_objects(&self, staging: &Path, names: &[String]) -> Result<JobId, RemoteError> {
        self.record("objects".to_owned());
        Remote::start_put_objects(&self.inner, staging, names)
    }
    fn start_get(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        Remote::start_get(&self.inner, key, dest)
    }
    fn start_get_objects(&self, dest: &Path, names: &[String]) -> Result<JobId, RemoteError> {
        Remote::start_get_objects(&self.inner, dest, names)
    }
    fn job(&self, id: JobId) -> Result<JobState, RemoteError> {
        Remote::job(&self.inner, id)
    }
    fn cancel(&self, id: JobId) -> Result<(), RemoteError> {
        Remote::cancel(&self.inner, id)
    }
    fn generation(&self) -> Result<String, RemoteError> {
        Remote::generation(&self.inner)
    }
    fn stat_legacy(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        Remote::stat_legacy(&self.inner, key)
    }
    fn start_get_legacy(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        Remote::start_get_legacy(&self.inner, key, dest)
    }
    fn start_put_legacy(&self, src: &Path, key: &str) -> Result<JobId, RemoteError> {
        if self.fail_raise {
            return Err(RemoteError::Unavailable(
                "the bucket refuses the write".to_owned(),
            ));
        }
        self.record(format!("legacy:{key}"));
        Remote::start_put_legacy(&self.inner, src, key)
    }
    fn start_list_legacy(&self) -> Result<JobId, RemoteError> {
        Remote::start_list_legacy(&self.inner)
    }
    fn legacy_listing(&self, job: JobId) -> Result<Vec<RemoteEntry>, RemoteError> {
        Remote::legacy_listing(&self.inner, job)
    }
}
