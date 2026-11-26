//! Rewrites the migration report while the runner serves (plan units M6.2
//! and M6.3): every second while a genesis or a join runs, and once more
//! when the runner stops. Reads the ledger, and the record of the legacy
//! conflict-copy cleanup (M6.4); the runner never waits for it.

use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::Result;
use brain_sync::genesis::{GenesisState, ledger_state, progress};
use brain_sync::join::{self, JoinState};

use super::{Report, write};
use crate::sync::v2::migrate::legacy_copies;

/// How often the runner rewrites the report while a migration runs.
const EVERY: Duration = Duration::from_secs(1);

/// Rewrites the report of a genesis or a join until it is done.
///
/// Stops on its own once it is, or once the ledger made its first contact
/// with neither under way. The runner starts it only while one is under way
/// or may start (`migrate::Prepared::report`).
pub struct Reporter {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Reporter {
    /// Starts reporting the ledger in `state_dir`.
    #[must_use]
    pub fn spawn(state_dir: &Path) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let state_dir = state_dir.to_path_buf();
        let thread = thread::spawn(move || {
            loop {
                if refresh(&state_dir) {
                    return;
                }
                match stopped.recv_timeout(EVERY) {
                    Err(RecvTimeoutError::Timeout) => {}
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                        refresh(&state_dir);
                        return;
                    }
                }
            }
        });
        Self {
            stop: Some(stop),
            thread: Some(thread),
        }
    }
}

impl Drop for Reporter {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What the ledger has to report now.
enum Look {
    /// A migration's report, and whether it is final.
    Report { report: Box<Report>, done: bool },
    /// Nothing yet: a join or a genesis may start at first contact.
    Waiting,
    /// Nothing, and nothing will start.
    Nothing,
}

/// Writes the report from the ledger. True once nothing more will change.
fn refresh(state_dir: &Path) -> bool {
    match look(state_dir) {
        Ok(Look::Report { report, done }) => {
            if let Err(error) = write(state_dir, &report) {
                crate::logging::log(format!("sync runner: migration report: {error:#}"));
            }
            done
        }
        Ok(Look::Waiting) => false,
        Ok(Look::Nothing) => true,
        Err(error) => {
            crate::logging::log(format!("sync runner: migration progress: {error:#}"));
            false
        }
    }
}

/// A genesis starts when the engine opens and a join just before the
/// ledger records its first contact, so a contacted ledger with neither
/// will never have one.
fn look(state_dir: &Path) -> Result<Look> {
    let tidied = || legacy_copies::read(state_dir);
    if let Some(progress) = progress(state_dir)? {
        return Ok(Look::Report {
            done: progress.state == GenesisState::Done,
            report: Box::new(Report {
                legacy_copies: tidied()?,
                ..Report::of_genesis(&progress)
            }),
        });
    }
    if let Some(progress) = join::progress(state_dir)? {
        return Ok(Look::Report {
            done: progress.state == JoinState::Done,
            report: Box::new(Report {
                legacy_copies: tidied()?,
                ..Report::of_join(&progress)
            }),
        });
    }
    Ok(if ledger_state(state_dir)?.contacted {
        Look::Nothing
    } else {
        Look::Waiting
    })
}
