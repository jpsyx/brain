//! A remote wrapper that records the key of every get it starts, so a test
//! can tell which downloads an engine asked for on any transport.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use brain_sync::remote::{JobId, JobState, PutMode, Remote, RemoteEntry, RemoteError};

/// The keys of the gets a `Recording` remote started. Clones share one log.
#[derive(Clone, Debug, Default)]
pub struct GetLog(Arc<Mutex<Vec<String>>>);

impl GetLog {
    /// How many gets started for keys under `prefix`.
    #[must_use]
    pub fn under(&self, prefix: &str) -> usize {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|key| key.starts_with(prefix))
            .count()
    }

    /// Every get's key, in the order they started.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn push(&self, key: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(key.to_owned());
    }
}

/// Forwards every call to `inner` and logs the key of each get.
pub struct Recording {
    inner: Box<dyn Remote>,
    gets: GetLog,
}

impl Recording {
    pub fn new(inner: Box<dyn Remote>) -> (Self, GetLog) {
        let gets = GetLog::default();
        (
            Self {
                inner,
                gets: gets.clone(),
            },
            gets,
        )
    }
}

impl Remote for Recording {
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, RemoteError> {
        self.inner.list(prefix)
    }

    fn stat(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        self.inner.stat(key)
    }

    fn delete(&self, key: &str) -> Result<(), RemoteError> {
        self.inner.delete(key)
    }

    fn start_put(&self, src: &Path, key: &str, mode: PutMode) -> Result<JobId, RemoteError> {
        self.inner.start_put(src, key, mode)
    }

    fn start_put_objects(
        &self,
        staging_objects: &Path,
        names: &[String],
    ) -> Result<JobId, RemoteError> {
        self.inner.start_put_objects(staging_objects, names)
    }

    fn start_get(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        self.gets.push(key);
        self.inner.start_get(key, dest)
    }

    fn job(&self, id: JobId) -> Result<JobState, RemoteError> {
        self.inner.job(id)
    }

    fn cancel(&self, id: JobId) -> Result<(), RemoteError> {
        self.inner.cancel(id)
    }

    fn generation(&self) -> Result<String, RemoteError> {
        self.inner.generation()
    }
}
