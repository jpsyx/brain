//! What an engine is built from (plan contract 5.8), and the local paths it
//! derives.

use std::path::{Path, PathBuf};

use crate::log::LogSink;
use crate::model::{Digest, WorkspaceId};

/// The delete guard's percentage when nothing else is configured.
pub const DEFAULT_MAX_DELETE_PERCENT: u8 = 50;

/// Files over this many bytes travel in the large transfer slots and are
/// captured as revisions of their own, when nothing else is configured.
pub const DEFAULT_LARGE_THRESHOLD: u64 = 8 * 1024 * 1024;

/// One workspace on one machine.
#[derive(Clone)]
pub struct EngineConfig {
    pub workspace: WorkspaceId,
    /// The workspace root. It must exist.
    pub root: PathBuf,
    /// `ledger.db`, `rcd.log`, `outgoing/`, `incoming/`.
    pub state_dir: PathBuf,
    /// `objects/`, `incoming/`, `install/`, `displaced/`. Same device as `root`.
    pub staging_dir: PathBuf,
    /// The machine's hardware UUID.
    pub hardware: String,
    /// The Brain user ID written on every revision.
    pub actor: String,
    /// rclone-style patterns of paths never captured or installed.
    pub excludes: Vec<String>,
    /// Files larger than this many bytes are never captured or installed.
    pub max_size: Option<u64>,
    /// A capture pass that would tombstone more than ten files and more than
    /// this percentage of the files on disk records none of its tombstones
    /// until a step confirms them ([`DEFAULT_MAX_DELETE_PERCENT`]).
    pub max_delete_percent: u8,
    /// Files over this many bytes use the large transfer slots and are each
    /// captured as a revision of their own ([`DEFAULT_LARGE_THRESHOLD`]).
    pub large_threshold: u64,
    /// Start a genesis (M6.2): on a ledger that never made contact, build
    /// the store by copying what the legacy tree already holds. A genesis
    /// that started resumes whatever this says, until it is done.
    pub legacy_reuse: bool,
    /// A directory laid out like the workspace root holding, for each
    /// table, the version this replica and the store last agreed on (M6.3
    /// review; Brain: the legacy engine's CSV baselines). A join compares a
    /// table it sees for the first time with it: only the cells that
    /// differ from it are this replica's edits. `None`, or a table its
    /// adapter cannot read there, leaves every differing cell an edit.
    pub join_base: Option<PathBuf>,
    /// Where diagnostic lines go. Hosts that do not care install
    /// [`crate::log::noop_sink`]; equality and debug output ignore it, so
    /// two configurations that differ only in their sink are the same
    /// configuration.
    pub log: LogSink,
}

impl std::fmt::Debug for EngineConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EngineConfig")
            .field("workspace", &self.workspace)
            .field("root", &self.root)
            .field("state_dir", &self.state_dir)
            .field("staging_dir", &self.staging_dir)
            .field("hardware", &self.hardware)
            .field("actor", &self.actor)
            .field("excludes", &self.excludes)
            .field("max_size", &self.max_size)
            .field("max_delete_percent", &self.max_delete_percent)
            .field("large_threshold", &self.large_threshold)
            .field("legacy_reuse", &self.legacy_reuse)
            .field("join_base", &self.join_base)
            .field("log", &"<sink>")
            .finish()
    }
}

impl PartialEq for EngineConfig {
    fn eq(&self, other: &Self) -> bool {
        self.workspace == other.workspace
            && self.root == other.root
            && self.state_dir == other.state_dir
            && self.staging_dir == other.staging_dir
            && self.hardware == other.hardware
            && self.actor == other.actor
            && self.excludes == other.excludes
            && self.max_size == other.max_size
            && self.max_delete_percent == other.max_delete_percent
            && self.large_threshold == other.large_threshold
            && self.legacy_reuse == other.legacy_reuse
            && self.join_base == other.join_base
    }
}

impl Eq for EngineConfig {}

/// The local paths of contract 5.8.
#[derive(Clone, Debug)]
pub(crate) struct Paths {
    pub root: PathBuf,
    /// `<state_dir>/outgoing/`: segment and head files being uploaded.
    pub outgoing: PathBuf,
    /// `<state_dir>/incoming/`: head, segment and format files being downloaded.
    pub incoming: PathBuf,
    /// `<staging_dir>/objects/`: staged blobs, mirroring the remote's `objects/`.
    pub objects: PathBuf,
    /// `<staging_dir>/incoming/`: blobs being downloaded, files being staged
    /// or installed.
    pub scratch: PathBuf,
    /// `<staging_dir>/install/`: files about to be installed, and after an
    /// exchange the files they replaced (M2).
    pub install: PathBuf,
    /// `<staging_dir>/displaced/`: files a deletion moved aside (M2).
    pub displaced: PathBuf,
    /// `<staging_dir>/quarantine/`: files the open-time sweep found in the
    /// install and displaced folders with no apply row naming them. Kept,
    /// never deleted: a lost row may have named a displaced file the user
    /// saved (final review I3). Made when first needed.
    pub quarantine: PathBuf,
    /// The tables a join merges against ([`EngineConfig::join_base`]).
    pub join_base: Option<PathBuf>,
}

impl Paths {
    pub fn new(config: &EngineConfig) -> Self {
        Self {
            root: config.root.clone(),
            outgoing: config.state_dir.join("outgoing"),
            incoming: config.state_dir.join("incoming"),
            objects: config.staging_dir.join("objects"),
            scratch: config.staging_dir.join("incoming"),
            install: config.staging_dir.join("install"),
            displaced: config.staging_dir.join("displaced"),
            quarantine: config.staging_dir.join("quarantine"),
            join_base: config.join_base.clone(),
        }
    }

    pub fn dirs(&self) -> [&Path; 6] {
        [
            &self.outgoing,
            &self.incoming,
            &self.objects,
            &self.scratch,
            &self.install,
            &self.displaced,
        ]
    }

    /// `<aa>/<hex>`: a blob's name under `objects/`, locally and remotely.
    pub fn object_name(digest: &Digest) -> String {
        let hex = digest.to_string();
        format!("{}/{hex}", &hex[..2])
    }

    /// Where a staged blob lives.
    pub fn staged(&self, digest: &Digest) -> PathBuf {
        let hex = digest.to_string();
        self.objects.join(&hex[..2]).join(hex)
    }

    /// A fresh file name in the staging scratch directory.
    pub fn scratch_file(&self, purpose: &str) -> PathBuf {
        self.scratch
            .join(format!("{purpose}-{}.tmp", uuid::Uuid::new_v4().simple()))
    }
}
