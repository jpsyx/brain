//! A remote wrapper that records the key of every get it starts, so a test
//! can tell which downloads an engine asked for on any transport, and the
//! prefix of every name listing it starts.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use brain_sync::remote::{JobId, JobState, PutMode, Remote, RemoteEntry, RemoteError};

/// The keys of the gets a `Recording` remote started, the keys of each get
/// job, and the prefix of each name listing. Clones share one log.
#[derive(Clone, Debug, Default)]
pub struct GetLog(
    Arc<Mutex<Vec<String>>>,
    Arc<Mutex<Vec<Vec<String>>>>,
    Arc<Mutex<Vec<String>>>,
);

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

    /// How many get jobs started for keys under `prefix`.
    #[must_use]
    pub fn jobs_under(&self, prefix: &str) -> usize {
        self.1
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|keys| keys.iter().any(|key| key.starts_with(prefix)))
            .count()
    }

    /// How many name listings started for prefixes under `prefix`.
    #[must_use]
    pub fn lists_under(&self, prefix: &str) -> usize {
        self.2
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|listed| listed.starts_with(prefix))
            .count()
    }

    fn push(&self, keys: &[String]) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(keys.iter().cloned());
        self.1
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(keys.to_vec());
    }
}

/// Forwards every call to `inner` and logs the key of each get and the
/// prefix of each name listing.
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
        self.gets.push(&[key.to_owned()]);
        self.inner.start_get(key, dest)
    }

    fn start_get_objects(&self, dest: &Path, names: &[String]) -> Result<JobId, RemoteError> {
        let keys: Vec<String> = names.iter().map(|name| format!("objects/{name}")).collect();
        self.gets.push(&keys);
        self.inner.start_get_objects(dest, names)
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

    fn start_list_names(&self, prefix: &str) -> Result<JobId, RemoteError> {
        self.gets
            .2
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(prefix.to_owned());
        self.inner.start_list_names(prefix)
    }

    fn listed_names(&self, job: JobId, each: &mut dyn FnMut(&str)) -> Result<(), RemoteError> {
        self.inner.listed_names(job, each)
    }
}
