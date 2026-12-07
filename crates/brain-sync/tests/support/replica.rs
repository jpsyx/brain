//! A replica: one engine whose workspace root, state directory and staging
//! directory are three subdirectories of one temporary directory, driven by a
//! manual clock.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use brain_sync::config::{DEFAULT_LARGE_THRESHOLD, DEFAULT_MAX_DELETE_PERCENT};
use brain_sync::remote::{JobState, Remote};
use brain_sync::table::TableAdapter;
use brain_sync::testing::{ManualClock, MemoryRemote};
use brain_sync::{Engine, EngineConfig, StepReport, Work, WorkspaceId};

/// How long a sync or a wait may take before the test calls it stuck.
pub const LIVENESS: Duration = Duration::from_secs(30);
/// Where every replica's clock starts: later than any test file's mtime.
pub const NOW_MS: i64 = 1_800_000_000_000;
/// A modification time for test files.
pub const T0: i64 = 1_763_500_000_000;

/// Makes the table adapters a replica's engine opens with, each time it
/// opens.
pub type Tables = Arc<dyn Fn() -> Vec<Box<dyn TableAdapter>> + Send + Sync>;

pub struct Replica {
    pub dir: tempfile::TempDir,
    pub engine: Engine,
    pub clock: ManualClock,
    config: EngineConfig,
    tables: Tables,
}

/// No table adapters.
#[must_use]
pub fn no_tables() -> Tables {
    Arc::new(Vec::new)
}

/// A fixed workspace id.
#[must_use]
pub fn workspace(n: u128) -> WorkspaceId {
    WorkspaceId(uuid::Uuid::from_u128(
        0x4444_4444_4444_4444_8444_0000_0000_0000 | n,
    ))
}

/// The engine configuration of a replica rooted at `dir`.
#[must_use]
pub fn config(dir: &Path, workspace: WorkspaceId, hardware: &str) -> EngineConfig {
    EngineConfig {
        workspace,
        root: dir.join("root"),
        state_dir: dir.join("state"),
        staging_dir: dir.join("staging"),
        hardware: hardware.to_owned(),
        actor: "member".to_owned(),
        excludes: Vec::new(),
        max_size: None,
        max_delete_percent: DEFAULT_MAX_DELETE_PERCENT,
        large_threshold: DEFAULT_LARGE_THRESHOLD,
        legacy_reuse: false,
        join_base: None,
        log: brain_sync::log::noop_sink(),
    }
}

impl Replica {
    pub fn new(remote: Box<dyn Remote>, workspace: WorkspaceId, hardware: &str) -> Self {
        Self::with_config(remote, workspace, hardware, |_| {})
    }

    /// A replica whose configuration `edit` adjusts before the engine opens.
    pub fn with_config(
        remote: Box<dyn Remote>,
        workspace: WorkspaceId,
        hardware: &str,
        edit: impl FnOnce(&mut EngineConfig),
    ) -> Self {
        Self::build(remote, workspace, hardware, edit, no_tables())
    }

    /// A replica whose engine opens with the adapters `tables` makes.
    pub fn with_tables(
        remote: Box<dyn Remote>,
        workspace: WorkspaceId,
        hardware: &str,
        tables: Tables,
    ) -> Self {
        Self::build(remote, workspace, hardware, |_| {}, tables)
    }

    /// A replica whose engine opens with the adapters `tables` makes and a
    /// configuration `edit` adjusted.
    pub fn build(
        remote: Box<dyn Remote>,
        workspace: WorkspaceId,
        hardware: &str,
        edit: impl FnOnce(&mut EngineConfig),
        tables: Tables,
    ) -> Self {
        let dir = tempfile::tempdir().expect("a replica directory");
        let mut config = config(dir.path(), workspace, hardware);
        edit(&mut config);
        fs::create_dir_all(&config.root).expect("create the workspace root");
        let clock = ManualClock::new(NOW_MS);
        let engine = Engine::open(config.clone(), remote, tables(), Box::new(clock.clone()))
            .expect("open the engine");
        Self {
            dir,
            engine,
            clock,
            config,
            tables,
        }
    }

    /// Drops the engine and opens a new one on the same directories, as a
    /// restart would.
    pub fn reopen(&mut self, remote: Box<dyn Remote>) {
        self.engine = Engine::open(
            self.config.clone(),
            remote,
            (self.tables)(),
            Box::new(self.clock.clone()),
        )
        .expect("reopen the engine");
    }

    /// Reopens the engine with its configuration adjusted by `edit`, as a
    /// restart after a settings change would.
    pub fn reopen_with(&mut self, remote: Box<dyn Remote>, edit: impl FnOnce(&mut EngineConfig)) {
        edit(&mut self.config);
        self.reopen(remote);
    }

    /// Closes the engine, runs `edit` on its state directory, then opens a
    /// new engine on the same directories, as a restart after the state
    /// directory changed underneath would.
    pub fn stopped(&mut self, remote: Box<dyn Remote>, edit: impl FnOnce(&Path)) {
        let parked = self.dir.path().join("parked");
        let _ = fs::remove_dir_all(&parked);
        let config = config(&parked, self.config.workspace, "parked");
        fs::create_dir_all(&config.root).expect("create a parked root");
        let placeholder = Engine::open(
            config,
            Box::new(MemoryRemote::new()),
            Vec::new(),
            Box::new(self.clock.clone()),
        )
        .expect("open a placeholder engine");
        drop(std::mem::replace(&mut self.engine, placeholder));
        edit(&self.config.state_dir);
        self.reopen(remote);
    }

    #[must_use]
    pub fn root(&self) -> PathBuf {
        self.config.root.clone()
    }

    /// Writes `content` to `path`, creating parents, and sets its mtime.
    pub fn write(&self, path: &str, content: &str, mtime_ms: i64) {
        let full = self.root().join(path);
        fs::create_dir_all(full.parent().expect("a parent")).expect("create parents");
        fs::write(&full, content).expect("write a workspace file");
        let ms = u64::try_from(mtime_ms).expect("a positive mtime");
        File::options()
            .write(true)
            .open(&full)
            .and_then(|file| file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(ms)))
            .expect("set the mtime");
    }

    #[must_use]
    pub fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.root().join(path)).ok()
    }

    /// The file's modification time in ms.
    #[must_use]
    pub fn mtime_ms(&self, path: &str) -> i64 {
        let meta = fs::metadata(self.root().join(path)).expect("stat a workspace file");
        meta.mtime() * 1_000 + meta.mtime_nsec() / 1_000_000
    }

    pub fn delete(&self, path: &str) {
        fs::remove_file(self.root().join(path)).expect("delete a workspace file");
    }

    /// Runs all work until settled. Panics when it fails or does not settle.
    pub fn sync(&mut self) -> StepReport {
        self.try_sync().expect("the sync settles")
    }

    pub fn try_sync(&mut self) -> anyhow::Result<StepReport> {
        self.engine.run_until_settled(&Work::all(), LIVENESS)
    }

    /// Every file under the workspace root, by relative path.
    #[must_use]
    pub fn tree(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        walk(&self.root(), &self.root(), &mut out);
        out
    }
}

fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(dir).expect("read a directory") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            walk(root, &path, out);
        } else {
            let rel = path.strip_prefix(root).expect("under the root");
            let key = rel.to_str().expect("a UTF-8 path").to_owned();
            out.insert(key, fs::read(&path).expect("read a file"));
        }
    }
}

/// Calls `done` until it returns true. Panics after the liveness timeout.
pub fn wait_until(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIVENESS;
    while !done() {
        assert!(
            Instant::now() < deadline,
            "condition not met in {LIVENESS:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// Downloads `key` and returns its bytes.
pub fn fetch(remote: &dyn Remote, key: &str) -> Vec<u8> {
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let dest = scratch.path().join("got");
    let job = remote.start_get(key, &dest).expect("start a get");
    wait_until(|| match remote.job(job).expect("poll a get") {
        JobState::Running { .. } => false,
        JobState::Done => true,
        JobState::Failed(text) => panic!("get of {key} failed: {text}"),
    });
    fs::read(&dest).expect("read the download")
}

/// Uploads `bytes` to `key`, overwriting.
pub fn upload(remote: &dyn Remote, key: &str, bytes: &[u8]) {
    let scratch = tempfile::tempdir().expect("a scratch directory");
    let src = scratch.path().join("put");
    fs::write(&src, bytes).expect("write the upload");
    let job = remote
        .start_put(&src, key, brain_sync::PutMode::Overwrite)
        .expect("start a put");
    wait_until(|| match remote.job(job).expect("poll a put") {
        JobState::Running { .. } => false,
        JobState::Done => true,
        JobState::Failed(text) => panic!("put of {key} failed: {text}"),
    });
}
