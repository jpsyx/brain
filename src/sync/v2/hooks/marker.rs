//! The durable "a skill re-render is due" mark (plan unit M5.6 review).
//!
//! A pass that applied a skill source writes `skills-render.pending` in the
//! v2 state directory before the hook hears of it. The hook renames it to
//! `skills-render.running` while it reconciles, removes that on success and
//! puts it back on failure, so a stop, a crash or a failed render is retried
//! by the next settled pass or the next runner. A source applied during a
//! render writes a new pending mark, which the next settled pass serves.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const PENDING: &str = "skills-render.pending";
const RUNNING: &str = "skills-render.running";

#[derive(Clone, Debug)]
pub(super) struct Marker {
    pending: PathBuf,
    running: PathBuf,
}

impl Marker {
    pub(super) fn new(state_dir: &Path) -> Self {
        Self {
            pending: state_dir.join(PENDING),
            running: state_dir.join(RUNNING),
        }
    }

    /// Records that a re-render is due.
    pub(super) fn set(&self) -> io::Result<()> {
        fs::write(&self.pending, b"")
    }

    /// Whether a re-render is due.
    pub(super) fn pending(&self) -> bool {
        self.pending.exists()
    }

    /// At start: a render a stopped runner left running is due again.
    pub(super) fn restore(&self) -> io::Result<()> {
        if !self.running.exists() {
            return Ok(());
        }
        if self.pending.exists() {
            fs::remove_file(&self.running)
        } else {
            fs::rename(&self.running, &self.pending)
        }
    }

    /// Marks the due render as running.
    pub(super) fn begin(&self) -> io::Result<()> {
        match fs::rename(&self.pending, &self.running) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    /// The running render succeeded.
    pub(super) fn done(&self) -> io::Result<()> {
        match fs::remove_file(&self.running) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    /// The running render failed: it is due again.
    pub(super) fn failed(&self) -> io::Result<()> {
        if self.running.exists() {
            fs::rename(&self.running, &self.pending)
        } else {
            self.set()
        }
    }
}
