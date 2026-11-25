//! The migration report (plan unit M6.2): `<state_dir>/migration-report.json`,
//! rewritten by the runner while a genesis advances, and the line `brain
//! sync status` shows from it.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context as _, Result};
use brain_sync::genesis::{GenesisState, Progress, Tally, progress};
use serde::{Deserialize, Serialize};

use crate::sync::v2::status::{ago, count, size};
use crate::theme::Theme;

/// How often the runner rewrites the report while a genesis runs.
const EVERY: Duration = Duration::from_secs(1);

/// The report's file name in the engine's state directory.
pub const FILE: &str = "migration-report.json";

/// A number of files and their bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub files: u64,
    pub bytes: u64,
}

/// What a migration did so far.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    /// `genesis`.
    pub mode: String,
    pub started_ms: Option<i64>,
    /// Set once the migration is done.
    pub finished_ms: Option<i64>,
    /// The distinct file contents captured, and their bytes.
    pub files: u64,
    pub bytes: u64,
    /// Of those, the ones the store holds.
    pub in_store: Count,
    pub copied_by_hash: Count,
    pub copied_by_time: Count,
    pub uploaded: Count,
    /// Paths not syncing, by kind.
    pub pending: BTreeMap<String, u64>,
    /// How many files the legacy tree listed.
    pub legacy_listed: Option<u64>,
}

impl From<Tally> for Count {
    fn from(tally: Tally) -> Self {
        Self {
            files: tally.files,
            bytes: tally.bytes,
        }
    }
}

impl Report {
    /// The report of a genesis from its progress.
    #[must_use]
    pub fn of_genesis(progress: &Progress) -> Self {
        Self {
            mode: "genesis".to_owned(),
            started_ms: progress.started_ms,
            finished_ms: (progress.state == GenesisState::Done)
                .then_some(progress.finished_ms)
                .flatten(),
            files: progress.files.files,
            bytes: progress.files.bytes,
            in_store: progress.remote.into(),
            copied_by_hash: progress.copied_by_hash.into(),
            copied_by_time: progress.copied_by_time.into(),
            uploaded: progress.uploaded.into(),
            pending: progress.pending.clone(),
            legacy_listed: progress.listed,
        }
    }
}

/// The report of `state_dir`, `None` when there is none.
///
/// # Errors
///
/// When the file exists and cannot be read.
pub fn read(state_dir: &Path) -> Result<Option<Report>> {
    let path = state_dir.join(FILE);
    match fs::read(&path) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes)
                .with_context(|| format!("reading {}", path.display()))?,
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// Replaces the report of `state_dir` whole.
///
/// # Errors
///
/// When the file cannot be written.
pub fn write(state_dir: &Path, report: &Report) -> Result<()> {
    let path = state_dir.join(FILE);
    let part = state_dir.join(format!("{FILE}.part"));
    let mut bytes = serde_json::to_vec_pretty(report)?;
    bytes.push(b'\n');
    fs::write(&part, bytes)
        .and_then(|()| fs::rename(&part, &path))
        .with_context(|| format!("writing {}", path.display()))
}

/// What the `Migration` row of `brain sync status` says.
#[must_use]
pub fn line(report: &Report, now_ms: i64, theme: Theme) -> String {
    let copied = report.copied_by_hash.files + report.copied_by_time.files;
    let Some(finished) = report.finished_ms else {
        let mut text = format!(
            "building the new store: {} of {} in place ({copied} copied, {} uploaded)",
            report.in_store.files,
            count(report.files, "file"),
            report.uploaded.files,
        );
        let waiting: u64 = report.pending.values().sum();
        if waiting > 0 {
            let _ = write!(text, ", {waiting} not syncing");
        }
        let _ = write!(text, ", started {}", ago(report.started_ms, now_ms));
        return if waiting > 0 {
            theme.warning(&text)
        } else {
            theme.value(&text)
        };
    };
    theme.success(&format!(
        "store built {}: {} copied server-side ({} by hash, {} by time), {} uploaded ({})",
        ago(Some(finished), now_ms),
        count(copied, "file"),
        report.copied_by_hash.files,
        report.copied_by_time.files,
        report.uploaded.files,
        size(report.uploaded.bytes),
    ))
}

/// Rewrites a genesis's report every second while the runner serves, and
/// once more when it is dropped. Stops on its own once genesis is done.
pub struct Reporter {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Reporter {
    /// Starts reporting the genesis of the ledger in `state_dir`.
    #[must_use]
    pub fn spawn(state_dir: &Path) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let state_dir = state_dir.to_path_buf();
        let thread = thread::spawn(move || {
            loop {
                let done = refresh(&state_dir);
                if done {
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

/// Writes the report from the ledger. True once genesis is done.
fn refresh(state_dir: &Path) -> bool {
    match progress(state_dir) {
        Ok(Some(progress)) => {
            if let Err(error) = write(state_dir, &Report::of_genesis(&progress)) {
                crate::logging::log(format!("sync runner: migration report: {error:#}"));
            }
            progress.state == GenesisState::Done
        }
        Ok(None) => false,
        Err(error) => {
            crate::logging::log(format!("sync runner: migration progress: {error:#}"));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_763_500_000_000;

    fn running() -> Report {
        Report {
            mode: "genesis".to_owned(),
            started_ms: Some(NOW - 180_000),
            files: 120,
            bytes: 4_096,
            in_store: Count {
                files: 80,
                bytes: 2_048,
            },
            copied_by_hash: Count {
                files: 70,
                bytes: 1_800,
            },
            copied_by_time: Count {
                files: 8,
                bytes: 200,
            },
            uploaded: Count {
                files: 2,
                bytes: 48,
            },
            pending: BTreeMap::from([("changing".to_owned(), 1)]),
            legacy_listed: Some(119),
            ..Report::default()
        }
    }

    #[test]
    fn a_running_migration_shows_its_progress() {
        let text = line(&running(), NOW, Theme::dark(false));
        assert_eq!(
            text,
            "building the new store: 80 of 120 files in place (78 copied, 2 uploaded), 1 not syncing, started 3 min ago"
        );
    }

    #[test]
    fn a_finished_migration_shows_a_summary() {
        let done = Report {
            finished_ms: Some(NOW - 7_200_000),
            in_store: Count {
                files: 120,
                bytes: 4_096,
            },
            pending: BTreeMap::new(),
            ..running()
        };
        let text = line(&done, NOW, Theme::dark(false));
        assert_eq!(
            text,
            "store built 2 h ago: 78 files copied server-side (70 by hash, 8 by time), 2 uploaded (48 B)"
        );
    }

    #[test]
    fn a_report_is_written_and_read_back() {
        let dir = tempfile::tempdir().expect("a state directory");
        assert_eq!(read(dir.path()).expect("no report yet"), None);
        write(dir.path(), &running()).expect("written");
        assert_eq!(read(dir.path()).expect("read"), Some(running()));
        let text = std::fs::read_to_string(dir.path().join(FILE)).expect("the file");
        assert!(text.contains("\"copied_by_hash\""), "{text}");
    }
}
