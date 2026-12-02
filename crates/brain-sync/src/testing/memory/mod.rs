//! An in-memory `Remote` with holds and injected faults, for tests.
//!
//! Clones share one store, so several engines can use the same remote. A job
//! finishes on the first `job()` call after it starts, unless a hold covers one
//! of its keys.

mod legacy;
mod listing;
mod store;

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::remote::{JobId, JobState, PutMode, Remote, RemoteCounts, RemoteEntry, RemoteError};
use store::{Job, Store, Work, entry, snapshot};

/// An in-memory remote. See the module documentation.
#[derive(Clone, Debug, Default)]
pub struct MemoryRemote(Arc<Mutex<Store>>);

/// How many operations ran.
///
/// A put counts once per key it writes, a get once per key it reads, a list
/// once per call, direct or started as a job. `object_puts` are the puts under `objects/`. A copy from
/// the legacy tree counts once when it runs and writes, and a listing of the
/// legacy tree once per call (M6.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub puts: u64,
    pub gets: u64,
    pub lists: u64,
    pub object_puts: u64,
    pub copies: u64,
    pub legacy_lists: u64,
}

impl MemoryRemote {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps every job that touches a key starting with `prefix` running.
    pub fn hold(&self, prefix: &str) {
        self.lock().holds.push(prefix.to_owned());
    }

    pub fn release(&self, prefix: &str) {
        self.lock().holds.retain(|held| held != prefix);
    }

    /// The next `n` calls of any `Remote` method return `Unavailable`.
    pub fn fail_next(&self, n: u32) {
        self.lock().failures = n;
    }

    /// Changes the generation and forgets every job, as a daemon restart
    /// would.
    pub fn bump_generation(&self) {
        let mut store = self.lock();
        store.generation += 1;
        store.jobs.clear();
    }

    /// The next `n` listings of exactly `prefix` (trailing `/` ignored),
    /// direct (`list`) or started as a job (`start_list_names`), return
    /// `Unavailable`. `0` ends an earlier injection.
    pub fn fail_lists(&self, prefix: &str, n: u32) {
        let prefix = prefix.trim_end_matches('/').to_owned();
        let mut store = self.lock();
        store.failing_lists.retain(|(listed, _)| *listed != prefix);
        if n > 0 {
            store.failing_lists.push((prefix, n));
        }
    }

    /// The next `n` jobs that touch a key starting with `prefix` fail when
    /// they would finish, writing nothing. `0` ends an earlier injection.
    pub fn fail_jobs(&self, prefix: &str, n: u32) {
        let mut store = self.lock();
        store.failing.retain(|(failing, _)| failing != prefix);
        if n > 0 {
            store.failing.push((prefix.to_owned(), n));
        }
    }

    /// The next `n` polls (`job()`) of jobs that touch a key starting with
    /// `prefix` return `error` while the job goes on. `0` ends an earlier
    /// injection.
    pub fn fail_polls(&self, prefix: &str, n: u32, error: RemoteError) {
        let mut store = self.lock();
        store
            .failing_polls
            .retain(|(failing, _, _)| failing != prefix);
        if n > 0 {
            store.failing_polls.push((prefix.to_owned(), error, n));
        }
    }

    /// The next `n` `cancel` calls return `Unavailable` and stop nothing.
    pub fn fail_cancels(&self, n: u32) {
        self.lock().failing_cancels = n;
    }

    /// Runs every job that has not ended and no hold covers, as a daemon
    /// runs its jobs whether anyone polls them or not. Counts no call and
    /// consumes no injected failure.
    pub fn run_jobs(&self) {
        self.lock().run_unpolled();
    }

    /// The next get of a key starting with `prefix` delivers bytes of the
    /// same length that differ from the stored ones. Each call spoils one
    /// more get.
    pub fn corrupt_next_get(&self, prefix: &str) {
        self.lock().corrupting.push(prefix.to_owned());
    }

    /// Drops a stored object, as a damaged store would. Counts no call and
    /// consumes no injected failure.
    pub fn remove(&self, key: &str) {
        self.lock().objects.remove(key);
    }

    /// Every stored key, sorted.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.lock().objects.keys().cloned().collect()
    }

    /// A stored object's bytes, read directly. Counts no call and consumes
    /// no injected failure.
    #[must_use]
    pub fn object(&self, key: &str) -> Option<Vec<u8>> {
        self.lock()
            .objects
            .get(key)
            .map(|object| object.bytes.clone())
    }

    #[must_use]
    pub fn counts(&self) -> Counts {
        self.lock().counts
    }

    /// Sets a stored object's modification time. Does nothing for a missing key.
    pub fn set_mod_time(&self, key: &str, ms: i64) {
        if let Some(object) = self.lock().objects.get_mut(key) {
            object.mod_time_ms = ms;
        }
    }

    fn lock(&self) -> MutexGuard<'_, Store> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Locks the store and consumes one injected failure, if any is left.
    fn call(&self) -> Result<MutexGuard<'_, Store>, RemoteError> {
        let mut store = self.lock();
        if store.failures > 0 {
            store.failures -= 1;
            return Err(RemoteError::Unavailable("injected failure".to_owned()));
        }
        Ok(store)
    }
}

impl Remote for MemoryRemote {
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, RemoteError> {
        let mut store = self.call()?;
        store.counts.lists += 1;
        store.remote_counts.calls += 1;
        if store.list_fails(prefix.trim_end_matches('/')) {
            return Err(RemoteError::Unavailable("injected list failure".to_owned()));
        }
        Ok(store
            .level(prefix)
            .map(|(key, object)| entry(key, object))
            .collect())
    }

    fn stat(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        let mut store = self.call()?;
        store.remote_counts.calls += 1;
        Ok(store.objects.get(key).map(|object| entry(key, object)))
    }

    fn delete(&self, key: &str) -> Result<(), RemoteError> {
        let mut store = self.call()?;
        store.remote_counts.calls += 1;
        store.objects.remove(key);
        drop(store);
        Ok(())
    }

    fn start_put(&self, src: &Path, key: &str, mode: PutMode) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.counts.puts += 1;
        store.counts.object_puts += u64::from(key.starts_with("objects/"));
        store.remote_counts.calls += 1;
        let work = match snapshot(src) {
            Ok(object) => Work::Put {
                writes: vec![(key.to_owned(), object)],
                mode,
            },
            Err(text) => Work::Broken(text),
        };
        Ok(store.start(vec![key.to_owned()], work))
    }

    fn start_put_objects(
        &self,
        staging_objects: &Path,
        names: &[String],
    ) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.counts.puts += names.len() as u64;
        store.counts.object_puts += names.len() as u64;
        if !names.is_empty() {
            store.remote_counts.calls += 1;
        }
        let keys: Vec<String> = names.iter().map(|name| format!("objects/{name}")).collect();
        let writes: Result<Vec<_>, String> = names
            .iter()
            .zip(&keys)
            .map(|(name, key)| {
                snapshot(&staging_objects.join(name)).map(|object| (key.clone(), object))
            })
            .collect();
        let work = match writes {
            Ok(writes) => Work::Put {
                writes,
                mode: PutMode::Immutable,
            },
            Err(text) => Work::Broken(text),
        };
        Ok(store.start(keys, work))
    }

    fn start_get(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.counts.gets += 1;
        store.remote_counts.calls += 1;
        store.remote_counts.downloads += 1;
        let work = Work::Get {
            gets: vec![(key.to_owned(), dest.to_path_buf())],
            batch: false,
        };
        Ok(store.start(vec![key.to_owned()], work))
    }

    fn start_get_objects(&self, dest: &Path, names: &[String]) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.counts.gets += names.len() as u64;
        if !names.is_empty() {
            store.remote_counts.calls += 1;
            store.remote_counts.downloads += names.len() as u64;
        }
        let gets: Vec<(String, std::path::PathBuf)> = names
            .iter()
            .map(|name| (format!("objects/{name}"), dest.join(name)))
            .collect();
        let keys = gets.iter().map(|(key, _)| key.clone()).collect();
        Ok(store.start(keys, Work::Get { gets, batch: true }))
    }

    fn job(&self, id: JobId) -> Result<JobState, RemoteError> {
        let mut store = self.call()?;
        let Some(job) = store.jobs.remove(&id.0) else {
            return Ok(JobState::Failed("unknown job".to_owned()));
        };
        if let Some(error) = store.poll_fails(&job) {
            store.jobs.insert(id.0, job);
            return Err(error);
        }
        let state = match &job.end {
            Some(end) => end.clone(),
            None if store.held(&job) => Ok(JobState::Running {
                bytes: 0,
                total: Some(job.total),
            }),
            None if store.fails(&job) => Ok(JobState::Failed("injected job failure".to_owned())),
            None => store.run(id.0, &job.work),
        };
        let finished = !matches!(state, Ok(JobState::Running { .. }));
        let end = if finished { Some(state.clone()) } else { None };
        store.jobs.insert(id.0, Job { end, ..job });
        state
    }

    fn cancel(&self, id: JobId) -> Result<(), RemoteError> {
        let mut store = self.call()?;
        if store.failing_cancels > 0 {
            store.failing_cancels -= 1;
            return Err(RemoteError::Unavailable(
                "injected cancel failure".to_owned(),
            ));
        }
        store
            .jobs
            .get_mut(&id.0)
            .ok_or_else(|| RemoteError::NotFound(format!("job {}", id.0)))?
            .end
            .get_or_insert_with(|| Ok(JobState::Failed("cancelled".to_owned())));
        drop(store);
        Ok(())
    }

    fn generation(&self) -> Result<String, RemoteError> {
        Ok(format!("memory-{}", self.call()?.generation))
    }

    fn remote_counts(&self) -> RemoteCounts {
        self.lock().remote_counts
    }

    fn start_list_names(&self, prefix: &str) -> Result<JobId, RemoteError> {
        self.start_listing(prefix)
    }

    fn listed_names(&self, job: JobId, each: &mut dyn FnMut(&str)) -> Result<(), RemoteError> {
        self.visit_listing(job, each)
    }

    fn start_list_legacy(&self) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.counts.legacy_lists += 1;
        store.remote_counts.calls += 1;
        Ok(store.start(vec![legacy::key("")], Work::ListLegacy))
    }

    fn legacy_listing(&self, job: JobId) -> Result<Vec<RemoteEntry>, RemoteError> {
        self.call()?
            .listings
            .get(&job.0)
            .cloned()
            .ok_or_else(|| RemoteError::NotFound(format!("listing {}", job.0)))
    }

    fn stat_legacy(&self, legacy_key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        let mut store = self.call()?;
        store.remote_counts.calls += 1;
        let found = legacy::stat(&store, legacy_key);
        drop(store);
        Ok(found)
    }

    fn start_copy_from_legacy(&self, legacy_key: &str, key: &str) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.remote_counts.calls += 1;
        let work = Work::Copy {
            from: legacy_key.to_owned(),
            to: key.to_owned(),
        };
        Ok(store.start(vec![key.to_owned()], work))
    }

    fn start_get_legacy(&self, legacy_key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.remote_counts.calls += 1;
        store.remote_counts.downloads += 1;
        let work = Work::GetLegacy {
            key: legacy_key.to_owned(),
            dest: dest.to_path_buf(),
        };
        Ok(store.start(vec![legacy::key(legacy_key)], work))
    }

    fn start_put_legacy(&self, src: &Path, legacy_key: &str) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.remote_counts.calls += 1;
        let work = match snapshot(src) {
            Ok(object) => Work::PutLegacy {
                key: legacy_key.to_owned(),
                object,
            },
            Err(text) => Work::Broken(text),
        };
        Ok(store.start(vec![legacy::key(legacy_key)], work))
    }
}

#[cfg(test)]
mod tests;
