//! The transport (design 4.8, plan contract 5.6). Listing, stat and delete are
//! direct calls. Every upload and download is a job: started, then polled.
//!
//! So is a listing whose size grows with history: a stream's log (M7.5) and
//! the legacy tree (M6.2).

pub mod daemon;

use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Cumulative remote operations started through a [`Remote`].
///
/// Local daemon queries (`job/status`, `core/stats`, `job/list`, `job/stop`)
/// are not counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteCounts {
    /// Remote calls started: lists, stats, deletes, uploads, downloads, and
    /// server-side copies.
    pub calls: u64,
    /// Remote object downloads started.
    pub downloads: u64,
}

impl RemoteCounts {
    /// How many calls and downloads happened since `before`.
    #[must_use]
    pub const fn since(self, before: Self) -> Self {
        Self {
            calls: self.calls.saturating_sub(before.calls),
            downloads: self.downloads.saturating_sub(before.downloads),
        }
    }
}

/// One object on the remote. `key` is relative to the v2 root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEntry {
    pub key: String,
    pub size: u64,
    pub mod_time_ms: i64,
    pub sha1: Option<String>,
}

/// A transfer the remote is running or has finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(pub u64);

/// Where a job stands. An immutable violation is not a state: `job()` reports
/// it as `Err(RemoteError::Immutable)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    Running { bytes: u64, total: Option<u64> },
    Done,
    Failed(String),
}

/// How a put treats a key that already holds bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PutMode {
    /// Succeeds when the key holds identical bytes, fails when it holds others.
    Immutable,
    /// Replaces whatever the key holds.
    Overwrite,
}

/// Why a remote call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteError {
    /// The remote could not be reached. Retry later.
    Unavailable(String),
    /// Different bytes already sit at an immutable key.
    Immutable(String),
    NotFound(String),
    Other(String),
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(text) => write!(f, "remote unavailable: {text}"),
            Self::Immutable(text) => write!(f, "immutable object differs: {text}"),
            Self::NotFound(text) => write!(f, "not found on the remote: {text}"),
            Self::Other(text) => write!(f, "remote error: {text}"),
        }
    }
}

impl std::error::Error for RemoteError {}

/// What a remote without a legacy tree answers to the legacy-tree methods.
fn no_legacy_tree() -> RemoteError {
    RemoteError::Other("this remote has no legacy tree".to_owned())
}

/// What a remote that cannot list in a job answers to the listing methods.
fn no_listing_jobs() -> RemoteError {
    RemoteError::Other("this remote cannot list in a job".to_owned())
}

/// A remote object store rooted at the v2 root, with the legacy tree beside
/// it (M6). The legacy-tree methods fail on a remote that has none, which is
/// what their default bodies do.
pub trait Remote: Send {
    /// One level of files under `prefix`. A missing prefix is empty.
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, RemoteError>;
    fn stat(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError>;
    /// Deleting a missing key succeeds.
    fn delete(&self, key: &str) -> Result<(), RemoteError>;

    /// Starts uploading `src` to `key`. Never waits for the transfer.
    fn start_put(&self, src: &Path, key: &str, mode: PutMode) -> Result<JobId, RemoteError>;
    /// Starts uploading `<staging_objects>/<name>` to `objects/<name>` for each
    /// name, immutably.
    fn start_put_objects(
        &self,
        staging_objects: &Path,
        names: &[String],
    ) -> Result<JobId, RemoteError>;
    /// Starts downloading `key` to the file `dest`.
    fn start_get(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError>;
    /// Starts downloading `objects/<name>` to `<dest>/<name>` for each name.
    /// A name the remote lacks is skipped: its file is not created and the
    /// job still ends `Done` (M2 review).
    fn start_get_objects(&self, dest: &Path, names: &[String]) -> Result<JobId, RemoteError>;
    fn job(&self, id: JobId) -> Result<JobState, RemoteError>;
    fn cancel(&self, id: JobId) -> Result<(), RemoteError>;

    /// Changes when the transport lost its jobs, for example after a daemon
    /// restart.
    fn generation(&self) -> Result<String, RemoteError>;

    /// Cumulative remote calls and downloads started through this transport.
    fn remote_counts(&self) -> RemoteCounts {
        RemoteCounts::default()
    }

    /// Starts listing the names of the files one level under `prefix`, the
    /// keys `list` would return, as a job: a stream's whole log can take
    /// longer to list than a direct call may, and a step never waits for it
    /// (M7.5). A remote that cannot fails, which its default body does.
    fn start_list_names(&self, prefix: &str) -> Result<JobId, RemoteError> {
        let _ = prefix;
        Err(no_listing_jobs())
    }

    /// Hands each name the listing job `job` found to `each`, in no set
    /// order, once `job()` reports it `Done`. The whole listing is never
    /// held: what `each` drops is gone. A missing prefix names nothing.
    fn listed_names(&self, job: JobId, each: &mut dyn FnMut(&str)) -> Result<(), RemoteError> {
        let _ = (job, each);
        Err(no_listing_jobs())
    }

    /// Starts listing every file of the legacy tree, recursively, with its
    /// SHA-1 where the backend has one, keyed by its path relative to the
    /// legacy root. The store's own prefix is left out. A job: a large
    /// bucket takes long to list, and a step never waits for it (M6.2).
    fn start_list_legacy(&self) -> Result<JobId, RemoteError> {
        Err(no_legacy_tree())
    }

    /// The entries of the listing job `job`, once `job()` reports it `Done`,
    /// sorted by key. A missing legacy root is empty.
    fn legacy_listing(&self, job: JobId) -> Result<Vec<RemoteEntry>, RemoteError> {
        let _ = job;
        Err(no_legacy_tree())
    }

    /// One file of the legacy tree, `None` when it is absent (M6.2).
    fn stat_legacy(&self, legacy_key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        let _ = legacy_key;
        Err(no_legacy_tree())
    }

    /// Starts a server-side copy of `legacy_key` to `key` in the store,
    /// immutably. A remote without hashes cannot refuse different bytes of
    /// the same size, so a caller must not rely on `Immutable` there (5.7).
    fn start_copy_from_legacy(&self, legacy_key: &str, key: &str) -> Result<JobId, RemoteError> {
        let _ = (legacy_key, key);
        Err(no_legacy_tree())
    }

    /// Starts downloading `legacy_key` to the file `dest`.
    fn start_get_legacy(&self, legacy_key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        let _ = (legacy_key, dest);
        Err(no_legacy_tree())
    }

    /// Starts uploading `src` to `legacy_key`, replacing what it holds. Only
    /// genesis writes the legacy tree, and only its workspace manifest.
    fn start_put_legacy(&self, src: &Path, legacy_key: &str) -> Result<JobId, RemoteError> {
        let _ = (src, legacy_key);
        Err(no_legacy_tree())
    }
}
