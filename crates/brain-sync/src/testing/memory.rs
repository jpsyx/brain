//! An in-memory `Remote` with holds and injected faults, for tests.
//!
//! Clones share one store, so several engines can use the same remote. A job
//! finishes on the first `job()` call after it starts, unless a hold covers one
//! of its keys.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use crate::remote::{JobId, JobState, PutMode, Remote, RemoteEntry, RemoteError};

/// An in-memory remote. See the module documentation.
#[derive(Clone, Debug, Default)]
pub struct MemoryRemote(Arc<Mutex<Store>>);

/// How many operations ran. A put counts once per key it writes, a get once
/// per start, a list once per call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub puts: u64,
    pub gets: u64,
    pub lists: u64,
}

#[derive(Debug, Default)]
struct Store {
    objects: BTreeMap<String, Object>,
    jobs: BTreeMap<u64, Job>,
    next_job: u64,
    holds: Vec<String>,
    failures: u32,
    /// Key prefixes whose next jobs fail, with how many are left.
    failing: Vec<(String, u32)>,
    /// Key prefixes whose next get delivers spoiled bytes, one per entry.
    corrupting: Vec<String>,
    counts: Counts,
    generation: u64,
}

#[derive(Clone, Debug)]
struct Object {
    bytes: Vec<u8>,
    mod_time_ms: i64,
}

#[derive(Debug)]
struct Job {
    keys: Vec<String>,
    total: u64,
    work: Work,
    end: Option<Result<JobState, RemoteError>>,
}

/// What a job does when it runs. Uploads read their sources when they start.
#[derive(Debug)]
enum Work {
    Put {
        writes: Vec<(String, Object)>,
        mode: PutMode,
    },
    Get {
        key: String,
        dest: PathBuf,
    },
    Broken(String),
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

    /// The next `n` jobs that touch a key starting with `prefix` fail when
    /// they would finish, writing nothing.
    pub fn fail_jobs(&self, prefix: &str, n: u32) {
        self.lock().failing.push((prefix.to_owned(), n));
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

impl Store {
    fn start(&mut self, keys: Vec<String>, work: Work) -> JobId {
        let total = match &work {
            Work::Put { writes, .. } => writes
                .iter()
                .map(|(_, object)| object.bytes.len() as u64)
                .sum(),
            Work::Get { key, .. } => self
                .objects
                .get(key)
                .map_or(0, |object| object.bytes.len() as u64),
            Work::Broken(_) => 0,
        };
        self.next_job += 1;
        self.jobs.insert(
            self.next_job,
            Job {
                keys,
                total,
                work,
                end: None,
            },
        );
        JobId(self.next_job)
    }

    fn held(&self, job: &Job) -> bool {
        job.keys
            .iter()
            .any(|key| self.holds.iter().any(|held| key.starts_with(held.as_str())))
    }

    /// Consumes one injected job failure covering one of the job's keys.
    fn fails(&mut self, job: &Job) -> bool {
        let Some((_, left)) = self.failing.iter_mut().find(|(prefix, left)| {
            *left > 0 && job.keys.iter().any(|key| key.starts_with(prefix.as_str()))
        }) else {
            return false;
        };
        *left -= 1;
        true
    }

    /// Consumes one injected corruption covering `key`.
    fn corrupts(&mut self, key: &str) -> bool {
        let Some(index) = self
            .corrupting
            .iter()
            .position(|prefix| key.starts_with(prefix.as_str()))
        else {
            return false;
        };
        self.corrupting.remove(index);
        true
    }

    fn run(&mut self, work: &Work) -> Result<JobState, RemoteError> {
        match work {
            Work::Broken(text) => Ok(JobState::Failed(text.clone())),
            Work::Get { key, dest } => {
                let Some(mut object) = self.objects.get(key).cloned() else {
                    return Ok(JobState::Failed(format!("{key}: object not found")));
                };
                if self.corrupts(key) {
                    for byte in &mut object.bytes {
                        *byte ^= 0x55;
                    }
                }
                Ok(download(&object, dest))
            }
            Work::Put { writes, mode } => {
                if *mode == PutMode::Immutable {
                    for (key, object) in writes {
                        if self
                            .objects
                            .get(key)
                            .is_some_and(|held| held.bytes != object.bytes)
                        {
                            return Err(RemoteError::Immutable(key.clone()));
                        }
                    }
                }
                for (key, object) in writes {
                    if *mode == PutMode::Overwrite || !self.objects.contains_key(key) {
                        self.objects.insert(key.clone(), object.clone());
                    }
                }
                Ok(JobState::Done)
            }
        }
    }
}

impl Remote for MemoryRemote {
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, RemoteError> {
        let mut store = self.call()?;
        store.counts.lists += 1;
        let dir = match prefix.trim_end_matches('/') {
            "" => String::new(),
            trimmed => format!("{trimmed}/"),
        };
        Ok(store
            .objects
            .iter()
            .filter(|(key, _)| {
                key.strip_prefix(&dir)
                    .is_some_and(|rest| !rest.contains('/'))
            })
            .map(|(key, object)| entry(key, object))
            .collect())
    }

    fn stat(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        Ok(self
            .call()?
            .objects
            .get(key)
            .map(|object| entry(key, object)))
    }

    fn delete(&self, key: &str) -> Result<(), RemoteError> {
        self.call()?.objects.remove(key);
        Ok(())
    }

    fn start_put(&self, src: &Path, key: &str, mode: PutMode) -> Result<JobId, RemoteError> {
        let mut store = self.call()?;
        store.counts.puts += 1;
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
        let work = Work::Get {
            key: key.to_owned(),
            dest: dest.to_path_buf(),
        };
        Ok(store.start(vec![key.to_owned()], work))
    }

    fn job(&self, id: JobId) -> Result<JobState, RemoteError> {
        let mut store = self.call()?;
        let Some(job) = store.jobs.remove(&id.0) else {
            return Ok(JobState::Failed("unknown job".to_owned()));
        };
        let state = match &job.end {
            Some(end) => end.clone(),
            None if store.held(&job) => Ok(JobState::Running {
                bytes: 0,
                total: Some(job.total),
            }),
            None if store.fails(&job) => Ok(JobState::Failed("injected job failure".to_owned())),
            None => store.run(&job.work),
        };
        let finished = !matches!(state, Ok(JobState::Running { .. }));
        let end = if finished { Some(state.clone()) } else { None };
        store.jobs.insert(id.0, Job { end, ..job });
        state
    }

    fn cancel(&self, id: JobId) -> Result<(), RemoteError> {
        self.call()?
            .jobs
            .get_mut(&id.0)
            .ok_or_else(|| RemoteError::NotFound(format!("job {}", id.0)))?
            .end
            .get_or_insert_with(|| Ok(JobState::Failed("cancelled".to_owned())));
        Ok(())
    }

    fn generation(&self) -> Result<String, RemoteError> {
        Ok(format!("memory-{}", self.call()?.generation))
    }
}

fn entry(key: &str, object: &Object) -> RemoteEntry {
    RemoteEntry {
        key: key.to_owned(),
        size: object.bytes.len() as u64,
        mod_time_ms: object.mod_time_ms,
        sha1: None,
    }
}

fn snapshot(src: &Path) -> Result<Object, String> {
    let read = || -> std::io::Result<Object> {
        let modified = fs::metadata(src)?.modified()?;
        Ok(Object {
            bytes: fs::read(src)?,
            mod_time_ms: mtime_ms(modified),
        })
    };
    read().map_err(|error| format!("{}: {error}", src.display()))
}

fn download(object: &Object, dest: &Path) -> JobState {
    let write = || -> std::io::Result<()> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(dest, &object.bytes)?;
        let ms = u64::try_from(object.mod_time_ms).unwrap_or(0);
        File::options()
            .write(true)
            .open(dest)?
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(ms))
    };
    match write() {
        Ok(()) => JobState::Done,
        Err(error) => JobState::Failed(format!("{}: {error}", dest.display())),
    }
}

fn mtime_ms(at: SystemTime) -> i64 {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn staged(dir: &Path, content: &str) -> std::path::PathBuf {
        let path = dir.join("src.txt");
        fs::write(&path, content).expect("write a source file");
        path
    }

    #[test]
    fn a_held_job_stays_running_until_released() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        remote.hold("objects/");
        let src = staged(scratch.path(), "held");
        let id = remote
            .start_put(&src, "objects/aa/held", PutMode::Immutable)
            .expect("start");
        for _ in 0..3 {
            assert!(matches!(remote.job(id), Ok(JobState::Running { .. })));
        }
        assert!(remote.stat("objects/aa/held").expect("stat").is_none());
        remote.release("objects/");
        assert_eq!(remote.job(id), Ok(JobState::Done));
        assert_eq!(remote.keys(), vec!["objects/aa/held".to_owned()]);
    }

    #[test]
    fn an_unheld_job_finishes_on_the_first_poll() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        remote.hold("objects/");
        let src = staged(scratch.path(), "free");
        let id = remote
            .start_put(&src, "heads/h.json", PutMode::Overwrite)
            .expect("start");
        assert_eq!(remote.job(id), Ok(JobState::Done));
    }

    #[test]
    fn fail_next_makes_calls_unavailable_then_recovers() {
        let remote = MemoryRemote::new();
        remote.fail_next(2);
        assert!(matches!(
            remote.list("heads"),
            Err(RemoteError::Unavailable(_))
        ));
        assert!(matches!(
            remote.stat("format.json"),
            Err(RemoteError::Unavailable(_))
        ));
        assert_eq!(remote.list("heads"), Ok(Vec::new()));
    }

    #[test]
    fn clones_share_one_store_and_count_operations() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        let other = remote.clone();
        let src = staged(scratch.path(), "shared");
        let id = remote
            .start_put(&src, "heads/h.json", PutMode::Overwrite)
            .expect("put");
        assert_eq!(remote.job(id), Ok(JobState::Done));
        let id = other
            .start_get("heads/h.json", &scratch.path().join("out"))
            .expect("get");
        assert_eq!(other.job(id), Ok(JobState::Done));
        other.list("heads").expect("list");
        assert_eq!(
            fs::read_to_string(scratch.path().join("out")).expect("read"),
            "shared"
        );
        assert_eq!(
            remote.counts(),
            Counts {
                puts: 1,
                gets: 1,
                lists: 1
            }
        );
    }

    #[test]
    fn set_mod_time_reaches_stat_and_downloads() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        let src = staged(scratch.path(), "timed");
        let id = remote
            .start_put(&src, "heads/h.json", PutMode::Overwrite)
            .expect("put");
        assert_eq!(remote.job(id), Ok(JobState::Done));
        remote.set_mod_time("heads/h.json", 1_763_500_000_123);
        let entry = remote.stat("heads/h.json").expect("stat").expect("present");
        assert_eq!(entry.mod_time_ms, 1_763_500_000_123);
        let dest = scratch.path().join("out");
        let id = remote.start_get("heads/h.json", &dest).expect("get");
        assert_eq!(remote.job(id), Ok(JobState::Done));
        let modified = fs::metadata(&dest)
            .and_then(|m| m.modified())
            .expect("mtime");
        assert_eq!(super::mtime_ms(modified), 1_763_500_000_123);
    }

    #[test]
    fn a_cancelled_job_fails_and_writes_nothing() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        remote.hold("heads/");
        let src = staged(scratch.path(), "never");
        let id = remote
            .start_put(&src, "heads/h.json", PutMode::Overwrite)
            .expect("put");
        remote.cancel(id).expect("cancel");
        remote.release("heads/");
        assert!(matches!(remote.job(id), Ok(JobState::Failed(_))));
        assert!(remote.keys().is_empty());
    }

    #[test]
    fn a_bumped_generation_loses_every_job() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        remote.hold("heads/");
        let before = remote.generation().expect("generation");
        let src = staged(scratch.path(), "lost");
        let id = remote
            .start_put(&src, "heads/h.json", PutMode::Overwrite)
            .expect("put");
        remote.bump_generation();
        remote.release("heads/");
        assert_ne!(remote.generation().expect("generation"), before);
        assert_eq!(
            remote.job(id),
            Ok(JobState::Failed("unknown job".to_owned()))
        );
        assert!(remote.keys().is_empty());
    }

    #[test]
    fn fail_jobs_fails_the_next_matching_jobs_only() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        remote.fail_jobs("objects/aa/", 1);
        let src = staged(scratch.path(), "bytes");
        let other = remote
            .start_put(&src, "objects/bb/x", PutMode::Immutable)
            .expect("put");
        assert_eq!(remote.job(other), Ok(JobState::Done));
        let failing = remote
            .start_put(&src, "objects/aa/x", PutMode::Immutable)
            .expect("put");
        assert!(matches!(remote.job(failing), Ok(JobState::Failed(_))));
        let again = remote
            .start_put(&src, "objects/aa/x", PutMode::Immutable)
            .expect("put");
        assert_eq!(remote.job(again), Ok(JobState::Done));
        assert_eq!(
            remote.keys(),
            vec!["objects/aa/x".to_owned(), "objects/bb/x".to_owned()]
        );
    }

    #[test]
    fn corrupt_next_get_spoils_one_matching_download_per_call() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        let src = staged(scratch.path(), "intact");
        for key in ["objects/aa/x", "heads/h.json"] {
            let id = remote
                .start_put(&src, key, PutMode::Overwrite)
                .expect("put");
            assert_eq!(remote.job(id), Ok(JobState::Done));
        }
        remote.corrupt_next_get("objects/");
        let get = |key: &str| {
            let dest = scratch.path().join("out");
            let id = remote.start_get(key, &dest).expect("get");
            assert_eq!(remote.job(id), Ok(JobState::Done));
            fs::read(&dest).expect("read")
        };
        assert_eq!(get("heads/h.json"), b"intact");
        let spoiled = get("objects/aa/x");
        assert_ne!(spoiled, b"intact");
        assert_eq!(spoiled.len(), b"intact".len());
        assert_eq!(get("objects/aa/x"), b"intact");
    }

    #[test]
    fn remove_drops_an_object_without_counting_a_call() {
        let scratch = tempfile::tempdir().expect("scratch");
        let remote = MemoryRemote::new();
        let src = staged(scratch.path(), "gone");
        let id = remote
            .start_put(&src, "objects/aa/x", PutMode::Immutable)
            .expect("put");
        assert_eq!(remote.job(id), Ok(JobState::Done));
        remote.fail_next(1);
        remote.remove("objects/aa/x");
        assert!(remote.keys().is_empty());
        assert!(remote.list("objects/aa").is_err(), "the failure is kept");
    }

    #[test]
    fn an_unknown_job_has_failed() {
        let remote = MemoryRemote::new();
        assert_eq!(
            remote.job(JobId(99)),
            Ok(JobState::Failed("unknown job".to_owned()))
        );
    }
}
