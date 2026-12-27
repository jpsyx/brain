//! The process that leads an agent's process group and stops it once its TUI is
//! gone.
//!
//! A process ID can come back within the second the system reports, so no other
//! process can prove that an ID still belongs to an agent, or signal it without
//! a gap in between. The guard needs no such proof. It holds a kernel lock for
//! as long as it lives, which nobody else can hold, and it signals only its own
//! process group, which cannot become another one while it is in it.

mod files;
mod run;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub use files::Guards;
pub use run::run_if_asked;

/// The first argument of a guard. A guard is not a TUI, whatever it runs.
pub const COMMAND: &str = "__agent-guard";

/// How to start an agent below its guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentGuard {
    /// This Brain.
    pub program: PathBuf,
    /// The lock the guard holds for as long as it lives.
    pub lock: PathBuf,
    /// The lock its TUI holds for as long as it lives.
    pub live: PathBuf,
}

impl AgentGuard {
    /// Arguments of [`Self::program`] that run `command` with `/bin/sh`. A TUI
    /// may start a Brain that replaced its own, so these never change within
    /// one compatibility epoch.
    #[must_use]
    pub fn arguments(&self, command: &str) -> Vec<OsString> {
        let path = |path: &Path| path.as_os_str().to_owned();
        vec![
            COMMAND.into(),
            path(&self.lock),
            path(&self.live),
            "/bin/sh".into(),
            "-c".into(),
            command.into(),
        ]
    }
}
