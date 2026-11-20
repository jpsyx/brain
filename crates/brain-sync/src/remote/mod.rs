//! The transport (design 4.8, plan contract 5.6). Listing, stat and delete are
//! direct calls. Every upload and download is a job: started, then polled.

pub mod daemon;

use std::fmt;
use std::path::Path;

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

/// A remote object store rooted at the v2 root. The legacy-tree methods of
/// contract 5.6 arrive with the milestones that need them (M6, M8).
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
}
