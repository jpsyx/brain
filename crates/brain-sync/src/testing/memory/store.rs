//! The shared state of the in-memory remote: its objects, its jobs, and the
//! faults a test injected.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::Counts;
use super::legacy::{self, Legacy};
use crate::remote::{JobId, JobState, PutMode, RemoteCounts, RemoteEntry, RemoteError};

#[derive(Debug, Default)]
pub(super) struct Store {
    pub(super) objects: BTreeMap<String, Object>,
    pub(super) jobs: BTreeMap<u64, Job>,
    pub(super) next_job: u64,
    pub(super) holds: Vec<String>,
    pub(super) failures: u32,
    /// Key prefixes whose next jobs fail, with how many are left.
    pub(super) failing: Vec<(String, u32)>,
    /// Listed prefixes whose next `list` calls fail, with how many are left.
    pub(super) failing_lists: Vec<(String, u32)>,
    /// How many of the next reads of a finished listing's names fail.
    pub(super) failing_name_reads: u32,
    /// Key prefixes whose jobs' next polls fail, with the error and how
    /// many are left.
    pub(super) failing_polls: Vec<(String, RemoteError, u32)>,
    /// How many of the next `cancel` calls fail.
    pub(super) failing_cancels: u32,
    /// `cancel` only asks: a job goes on until `end_stops`.
    pub(super) delayed_stops: bool,
    /// Key prefixes whose next get delivers spoiled bytes, one per entry.
    pub(super) corrupting: Vec<String>,
    pub(super) counts: Counts,
    pub(super) remote_counts: RemoteCounts,
    pub(super) generation: u64,
    /// The legacy tree beside the store (M6.2), by its own keys.
    pub(super) legacy: BTreeMap<String, Legacy>,
    /// How many of the next copies from the legacy tree fail.
    pub(super) failing_copies: u32,
    /// The entries of each finished legacy listing, by job.
    pub(super) listings: BTreeMap<u64, Vec<RemoteEntry>>,
    /// The names each finished listing job found (M7.5), by job.
    pub(super) names: BTreeMap<u64, Vec<String>>,
}

#[derive(Clone, Debug)]
pub(super) struct Object {
    pub(super) bytes: Vec<u8>,
    pub(super) mod_time_ms: i64,
}

#[derive(Debug)]
pub(super) struct Job {
    pub(super) keys: Vec<String>,
    pub(super) total: u64,
    pub(super) work: Work,
    pub(super) end: Option<Result<JobState, RemoteError>>,
    /// Told to stop while stops are delayed: it ends at `end_stops`.
    pub(super) stop_asked: bool,
}

/// What a job does when it runs. Uploads read their sources when they start.
#[derive(Debug)]
pub(super) enum Work {
    Put {
        writes: Vec<(String, Object)>,
        mode: PutMode,
    },
    /// Each key to its file. A single get fails on a missing key; a batch
    /// skips it, as rclone's `sync/copy` with a file list does.
    Get {
        gets: Vec<(String, PathBuf)>,
        batch: bool,
    },
    /// A server-side copy from the legacy tree into the store.
    Copy {
        from: String,
        to: String,
    },
    GetLegacy {
        key: String,
        dest: PathBuf,
    },
    PutLegacy {
        key: String,
        object: Object,
    },
    /// A listing of the legacy tree, taken when the job finishes.
    ListLegacy,
    /// The names one level under a prefix, taken when the job finishes.
    ListNames(String),
    Broken(String),
}

impl Store {
    pub(super) fn start(&mut self, keys: Vec<String>, work: Work) -> JobId {
        let total = match &work {
            Work::Put { writes, .. } => writes
                .iter()
                .map(|(_, object)| object.bytes.len() as u64)
                .sum(),
            Work::Get { gets, .. } => gets
                .iter()
                .filter_map(|(key, _)| self.objects.get(key))
                .map(|object| object.bytes.len() as u64)
                .sum(),
            Work::Copy { from: key, .. } | Work::GetLegacy { key, .. } => self
                .legacy
                .get(key)
                .map_or(0, |legacy| legacy.object.bytes.len() as u64),
            Work::PutLegacy { object, .. } => object.bytes.len() as u64,
            Work::ListLegacy | Work::ListNames(_) | Work::Broken(_) => 0,
        };
        self.next_job += 1;
        self.jobs.insert(
            self.next_job,
            Job {
                keys,
                total,
                work,
                end: None,
                stop_asked: false,
            },
        );
        JobId(self.next_job)
    }

    /// Stops job `id`: at once, or, while stops are delayed, at `end_stops`.
    pub(super) fn cancel(&mut self, id: JobId) -> Result<(), RemoteError> {
        if self.failing_cancels > 0 {
            self.failing_cancels -= 1;
            return Err(RemoteError::Unavailable(
                "injected cancel failure".to_owned(),
            ));
        }
        let delayed = self.delayed_stops;
        let job = self
            .jobs
            .get_mut(&id.0)
            .ok_or_else(|| RemoteError::NotFound(format!("job {}", id.0)))?;
        if delayed {
            job.stop_asked = true;
        } else {
            job.end.get_or_insert_with(|| Ok(cancelled()));
        }
        Ok(())
    }

    /// Every job told to stop that has not ended ends now, writing nothing.
    pub(super) fn end_stops(&mut self) {
        for job in self.jobs.values_mut().filter(|job| job.stop_asked) {
            job.end.get_or_insert_with(|| Ok(cancelled()));
        }
    }

    /// The objects one level under `prefix`, by key.
    pub(super) fn level<'a>(
        &'a self,
        prefix: &str,
    ) -> impl Iterator<Item = (&'a String, &'a Object)> + 'a {
        let dir = match prefix.trim_end_matches('/') {
            "" => String::new(),
            trimmed => format!("{trimmed}/"),
        };
        self.objects.iter().filter(move |(key, _)| {
            key.strip_prefix(&dir)
                .is_some_and(|rest| !rest.contains('/'))
        })
    }

    /// Consumes one injected failure of a listing of exactly `listed`.
    pub(super) fn list_fails(&mut self, listed: &str) -> bool {
        let Some((_, left)) = self
            .failing_lists
            .iter_mut()
            .find(|(failing, left)| failing == listed && *left > 0)
        else {
            return false;
        };
        *left -= 1;
        true
    }

    pub(super) fn held(&self, job: &Job) -> bool {
        job.keys
            .iter()
            .any(|key| self.holds.iter().any(|held| key.starts_with(held.as_str())))
    }

    /// Consumes one injected job failure covering one of the job's keys.
    pub(super) fn fails(&mut self, job: &Job) -> bool {
        let Some((_, left)) = self.failing.iter_mut().find(|(prefix, left)| {
            *left > 0 && job.keys.iter().any(|key| key.starts_with(prefix.as_str()))
        }) else {
            return false;
        };
        *left -= 1;
        true
    }

    /// Consumes one injected poll failure covering one of the job's keys.
    pub(super) fn poll_fails(&mut self, job: &Job) -> Option<RemoteError> {
        let (_, error, left) = self.failing_polls.iter_mut().find(|(prefix, _, left)| {
            *left > 0 && job.keys.iter().any(|key| key.starts_with(prefix.as_str()))
        })?;
        *left -= 1;
        Some(error.clone())
    }

    /// Runs every job that has not ended and no hold covers to its end, as
    /// a daemon runs its jobs whether anyone polls them or not.
    pub(super) fn run_unpolled(&mut self) {
        let ids: Vec<u64> = self
            .jobs
            .iter()
            .filter(|(_, job)| job.end.is_none() && !self.held(job))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(job) = self.jobs.remove(&id) {
                let end = self.run(id, &job.work);
                self.jobs.insert(
                    id,
                    Job {
                        end: Some(end),
                        ..job
                    },
                );
            }
        }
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

    /// Runs job `id`'s work to its end. A listing keeps what it found.
    pub(super) fn run(&mut self, id: u64, work: &Work) -> Result<JobState, RemoteError> {
        match work {
            Work::Broken(text) => Ok(JobState::Failed(text.clone())),
            Work::ListLegacy => {
                let entries = legacy::list(self);
                self.listings.insert(id, entries);
                Ok(JobState::Done)
            }
            Work::ListNames(prefix) => {
                let names = self.level(prefix).map(|(key, _)| key.clone()).collect();
                self.names.insert(id, names);
                Ok(JobState::Done)
            }
            Work::Copy { from, to } => legacy::copy(self, from, to),
            Work::GetLegacy { key, dest } => Ok(legacy::get(self, key, dest)),
            Work::PutLegacy { key, object } => {
                legacy::put(self, key, object);
                Ok(JobState::Done)
            }
            Work::Get { gets, batch } => {
                for (key, dest) in gets {
                    let Some(mut object) = self.objects.get(key).cloned() else {
                        if *batch {
                            continue;
                        }
                        return Ok(JobState::Failed(format!("{key}: object not found")));
                    };
                    if self.corrupts(key) {
                        for byte in &mut object.bytes {
                            *byte ^= 0x55;
                        }
                    }
                    let state = download(&object, dest);
                    if state != JobState::Done {
                        return Ok(state);
                    }
                }
                Ok(JobState::Done)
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

fn cancelled() -> JobState {
    JobState::Failed("cancelled".to_owned())
}

pub(super) fn entry(key: &str, object: &Object) -> RemoteEntry {
    RemoteEntry {
        key: key.to_owned(),
        size: object.bytes.len() as u64,
        mod_time_ms: object.mod_time_ms,
        sha1: None,
    }
}

pub(super) fn snapshot(src: &Path) -> Result<Object, String> {
    let read = || -> std::io::Result<Object> {
        let modified = fs::metadata(src)?.modified()?;
        Ok(Object {
            bytes: fs::read(src)?,
            mod_time_ms: mtime_ms(modified),
        })
    };
    read().map_err(|error| format!("{}: {error}", src.display()))
}

pub(super) fn download(object: &Object, dest: &Path) -> JobState {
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

pub(super) fn mtime_ms(at: SystemTime) -> i64 {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}
