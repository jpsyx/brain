//! Editor protection (plan unit M5.8, contract 5.8, design 4.9).
//!
//! A lease keeps the engine from installing over a path: the install records
//! a `protected` row and moves on, for files and documents alike. Capture
//! and publish never wait for a lease, so an edit saved under one is
//! published as usual. A manual lease lasts until [`unprotect`]; a process
//! lease while its process runs, judged by its start time so a recycled
//! process ID never keeps it alive. When a lease ends, the engine removes
//! its row, hints the path and makes its targets dirty, so the change the
//! lease held back is resolved against whatever was saved meanwhile.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use crate::clock::{Clock, SystemClock};
use crate::ledger::{Board, Ledger, PendingKind};
use crate::model::RelPath;

/// How long a process lease the probe found alive counts as alive before an
/// install asks the probe again. The runner's own check asks every time.
const PROBED_FOR_MS: i64 = 5_000;

/// Who holds a lease.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeaseOwner {
    /// Held until `unprotect`.
    Manual,
    /// Held while the process `pid` that started at `started` runs.
    Process { pid: u32, started: String },
}

impl LeaseOwner {
    /// The stored owner: `manual` or `pid:<pid>:<start>`.
    #[must_use]
    pub fn to_text(&self) -> String {
        match self {
            Self::Manual => "manual".to_owned(),
            Self::Process { pid, started } => format!("pid:{pid}:{started}"),
        }
    }

    /// The owner a stored text names; `None` for text this engine does not
    /// know.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        if text == "manual" {
            return Some(Self::Manual);
        }
        let rest = text.strip_prefix("pid:")?;
        let (pid, started) = rest.split_once(':')?;
        Some(Self::Process {
            pid: pid.parse().ok()?,
            started: started.to_owned(),
        })
    }
}

/// Tells whether a process still runs.
pub trait ProcessProbe: Send {
    /// The start time of process `pid` as text; `None` when it is gone.
    fn started(&self, pid: u32) -> Option<String>;
}

/// The probe of a real system: `ps -o lstart= -p <pid>`, its words joined by
/// single spaces. A `ps` that cannot run says the process is gone.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemProbe;

impl ProcessProbe for SystemProbe {
    fn started(&self, pid: u32) -> Option<String> {
        let output = Command::new("ps")
            .args(["-o", "lstart=", "-p", &pid.to_string()])
            .env("LC_ALL", "C")
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let words: Vec<&str> = text.split_whitespace().collect();
        (!words.is_empty()).then(|| words.join(" "))
    }
}

/// Protects `path` in the workspace whose state directory is `state_dir`.
/// Protecting a path twice with one owner is one lease.
///
/// # Errors
///
/// When the ledger cannot be opened or written.
pub fn protect(state_dir: &Path, path: &RelPath, owner: &LeaseOwner) -> anyhow::Result<()> {
    Board::open(state_dir)?.add_lease(path.as_str(), &owner.to_text(), SystemClock.now_ms())
}

/// Removes the manual leases of `path` and returns how many there were.
/// Process leases end with their process.
///
/// # Errors
///
/// When the ledger cannot be opened or written.
pub fn unprotect(state_dir: &Path, path: &RelPath) -> anyhow::Result<usize> {
    Board::open(state_dir)?.remove_lease(path.as_str(), &LeaseOwner::Manual.to_text())
}

/// Every lease, by path and owner.
///
/// # Errors
///
/// When the ledger cannot be opened or read.
pub fn leases(state_dir: &Path) -> anyhow::Result<Vec<(RelPath, LeaseOwner)>> {
    Ok(parse_rows(Board::open(state_dir)?.lease_rows()?))
}

/// The leases stored rows name; a row this engine cannot read is left out.
pub(crate) fn parse_rows(rows: Vec<(String, String)>) -> Vec<(RelPath, LeaseOwner)> {
    rows.into_iter()
        .filter_map(|(path, owner)| Some((RelPath::new(&path).ok()?, LeaseOwner::parse(&owner)?)))
        .collect()
}

/// The engine's view of the leases: the probe, and the process leases it
/// found alive recently.
pub(crate) struct Leases {
    probe: Box<dyn ProcessProbe>,
    alive: BTreeMap<(u32, String), i64>,
    /// Where diagnostic lines go.
    log: crate::log::LogSink,
}

impl Default for Leases {
    fn default() -> Self {
        Self {
            probe: Box::new(SystemProbe),
            alive: BTreeMap::new(),
            log: crate::log::noop_sink(),
        }
    }
}

impl Leases {
    pub fn set_probe(&mut self, probe: Box<dyn ProcessProbe>) {
        self.probe = probe;
        self.alive.clear();
    }

    pub fn set_log(&mut self, log: crate::log::LogSink) {
        self.log = log;
    }

    fn log(&self, line: &str) {
        crate::log::log_line(&self.log, line);
    }

    /// True when a live lease protects `path`. A process lease whose
    /// process is gone is removed on the way.
    pub fn live(&mut self, ledger: &mut Ledger, path: &RelPath, now: i64) -> anyhow::Result<bool> {
        let mut live = false;
        for text in ledger.lease_owners(path.as_str())? {
            match LeaseOwner::parse(&text) {
                Some(LeaseOwner::Process { pid, started }) => {
                    let key = (pid, started);
                    let fresh = self
                        .alive
                        .get(&key)
                        .is_some_and(|at| now.saturating_sub(*at) < PROBED_FOR_MS);
                    if fresh {
                        live = true;
                    } else if self.probe.started(key.0).as_deref() == Some(key.1.as_str()) {
                        self.alive.insert(key, now);
                        live = true;
                    } else {
                        self.log(&format!(
                            "brain-sync lease: process pid={} no longer holds {}; ending its lease (a failed ps probe also reads as gone)",
                            key.0,
                            path.as_str()
                        ));
                        self.alive.remove(&key);
                        ledger.remove_lease(path.as_str(), &text)?;
                    }
                }
                // Manual, or an owner a newer engine wrote: held.
                _ => live = true,
            }
        }
        Ok(live)
    }

    /// Asks the probe about every process lease and removes those whose
    /// process is gone. Returns the paths whose protection ended: those that
    /// lost their last lease here, and those with a `protected` row and no
    /// lease left (an `unprotect` from another process). Their `protected`
    /// rows are cleared.
    pub fn check(&mut self, ledger: &mut Ledger) -> anyhow::Result<Vec<RelPath>> {
        self.alive.clear();
        let mut held = BTreeSet::new();
        let mut ended = BTreeSet::new();
        for (path, text) in ledger.lease_rows()? {
            match LeaseOwner::parse(&text) {
                Some(LeaseOwner::Process { pid, started }) => {
                    if self.probe.started(pid).as_deref() == Some(started.as_str()) {
                        held.insert(path);
                    } else {
                        self.log(&format!(
                            "brain-sync lease: process pid={pid} no longer holds {path}; ending its lease (a failed ps probe also reads as gone)"
                        ));
                        ledger.remove_lease(&path, &text)?;
                        ended.insert(path);
                    }
                }
                _ => {
                    held.insert(path);
                }
            }
        }
        for row in ledger.pending()? {
            if row.kind == PendingKind::Protected {
                ended.insert(row.path);
            }
        }
        let mut out = Vec::new();
        for path in ended.difference(&held) {
            ledger.clear_pending(path, &[PendingKind::Protected])?;
            out.extend(RelPath::new(path).ok());
        }
        Ok(out)
    }
}
