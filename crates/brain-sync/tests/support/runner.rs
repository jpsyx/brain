//! A runner on a thread (plan unit M4.2): one workspace's directories under
//! a temporary directory, an engine on a `MemoryRemote` with the wall clock,
//! and the fast timing the runner tests use.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use brain_sync::client::{self, RequestArgs, RequestId, RequestKind};
use brain_sync::ledger::{AttemptRow, Board};
use brain_sync::runner::{self, ExitReason, RunOptions, try_lock};
use brain_sync::testing::{Hooks, MemoryRemote};
use brain_sync::{Digest, Engine, EngineConfig, RelPath, SystemClock, layout};
use sha2::{Digest as _, Sha256};

use super::replica::{config, wait_until, workspace};

/// The runner tests' timing: a 5 ms tick, a 20 ms debounce, a 300 ms idle
/// exit, a 10 ms first retry, and no periodic reconcile within a test.
#[must_use]
pub fn options() -> RunOptions {
    RunOptions {
        debounce: Duration::from_millis(20),
        idle_exit: Duration::from_millis(300),
        tick: Duration::from_millis(5),
        reconcile_every: Duration::from_secs(3_600),
        retry: Duration::from_millis(10),
        stop: Arc::new(AtomicBool::new(false)),
        log: brain_sync::log::noop_sink(),
    }
}

/// One workspace: root, state and staging directories.
pub struct Space {
    pub dir: tempfile::TempDir,
    pub config: EngineConfig,
}

/// A runner thread and the sending end of its hints channel.
pub struct Running {
    pub thread: JoinHandle<anyhow::Result<ExitReason>>,
    pub hints: Sender<Vec<RelPath>>,
    pub stop: Arc<AtomicBool>,
}

impl Running {
    /// Waits for the runner to return.
    pub fn join(self) -> anyhow::Result<ExitReason> {
        wait_until(|| self.thread.is_finished());
        self.thread
            .join()
            .expect("the runner thread does not panic")
    }

    pub fn hint(&self, paths: &[&str]) {
        let paths = paths.iter().map(|path| rel(path)).collect();
        self.hints.send(paths).expect("the runner takes hints");
    }
}

impl Space {
    #[must_use]
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("a workspace directory");
        let config = config(dir.path(), workspace(4), "hw-runner");
        fs::create_dir_all(&config.root).expect("create the workspace root");
        Self { dir, config }
    }

    #[must_use]
    pub fn state(&self) -> &Path {
        &self.config.state_dir
    }

    #[must_use]
    pub fn path(&self, path: &str) -> PathBuf {
        self.config.root.join(path)
    }

    /// An engine on `remote`, opened on this workspace's directories.
    #[must_use]
    pub fn engine(&self, remote: &MemoryRemote) -> Engine {
        Engine::open(
            self.config.clone(),
            Box::new(remote.clone()),
            Vec::new(),
            Box::new(SystemClock),
        )
        .expect("open the engine")
    }

    /// Takes the lock and runs `engine` on a thread with `options`.
    pub fn start_with(&self, engine: Engine, options: RunOptions) -> Running {
        let lock = try_lock(self.state(), "test")
            .expect("try the runner lock")
            .expect("no other runner holds the lock");
        let (hints, receiver) = mpsc::channel();
        let stop = Arc::clone(&options.stop);
        let thread = thread::spawn(move || runner::run(engine, lock, receiver, &options));
        Running {
            thread,
            hints,
            stop,
        }
    }

    /// Starts a runner on `remote` with the test timing.
    pub fn start(&self, remote: &MemoryRemote) -> Running {
        self.start_with(self.engine(remote), options())
    }

    /// Starts a runner whose engine stops at the test hooks `hooks`.
    pub fn start_hooked(&self, remote: &MemoryRemote, hooks: Hooks) -> Running {
        let mut engine = self.engine(remote);
        engine.set_test_hooks(hooks);
        self.start_with(engine, options())
    }

    pub fn write(&self, path: &str, content: &str) {
        let full = self.path(path);
        fs::create_dir_all(full.parent().expect("a parent")).expect("create parents");
        fs::write(full, content).expect("write a workspace file");
    }

    #[must_use]
    pub fn board(&self) -> Board {
        Board::open(self.state()).expect("open the runner tables")
    }

    pub fn enqueue(&self, kind: RequestKind, args: &RequestArgs) -> RequestId {
        client::enqueue(self.state(), kind, args).expect("enqueue a request")
    }

    /// True once request `id` is done.
    #[must_use]
    pub fn done(&self, id: RequestId) -> bool {
        self.board()
            .request(id.0)
            .expect("read a request")
            .expect("the request exists")
            .done
            .is_some()
    }

    /// Waits until request `id` is done.
    pub fn wait_done(&self, id: RequestId) {
        wait_until(|| self.done(id));
    }

    #[must_use]
    pub fn attempts(&self) -> Vec<AttemptRow> {
        self.board().attempts().expect("read the attempts")
    }

    /// The status table's value for `key`.
    #[must_use]
    pub fn status(&self, key: &str) -> Option<String> {
        self.board()
            .status_values()
            .expect("read the status")
            .get(key)
            .cloned()
    }

    /// Waits until a pass finished and the runner shows it is idle.
    pub fn wait_settled(&self) {
        wait_until(|| {
            self.attempts()
                .iter()
                .any(|attempt| attempt.outcome.as_deref() == Some("done"))
                && self.status("phase").as_deref() == Some("idle")
        });
    }
}

#[must_use]
pub fn rel(path: &str) -> RelPath {
    RelPath::new(path).expect("a valid test path")
}

/// The remote key of the blob holding `content`.
#[must_use]
pub fn object_key(content: &str) -> String {
    layout::object(&Digest(Sha256::digest(content.as_bytes()).into()))
}
