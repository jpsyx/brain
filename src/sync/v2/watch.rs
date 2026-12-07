//! The v2 watcher (plan unit M4.4, design 4.7).
//!
//! It turns native filesystem events (FSEvents on macOS, inotify on Linux)
//! into batches of workspace-relative path hints for the runner. It decides
//! nothing about debounce; the scheduler owns that. FSEvents can drop events,
//! so a missed hint is covered by the runner's periodic stat-only reconcile,
//! and every dropped-event signal it does report reaches `overflow`.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context;
use brain_sync::RelPath;
use notify::event::{AccessKind, AccessMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// How long the thread keeps collecting after the first event of a batch.
const BATCH: Duration = Duration::from_millis(50);

enum Input {
    Event(notify::Result<notify::Event>),
    Stop,
}

/// Owns the native watcher and its thread. Dropping it stops both and waits
/// for the thread to end.
pub struct WatchHandle {
    watcher: Option<RecommendedWatcher>,
    stop: Sender<Input>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(Input::Stop);
        drop(self.watcher.take());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            crate::logging::log("sync v2 watch: the watcher thread panicked while stopping");
        }
    }
}

/// Watch `root` recursively, sending batches of changed paths on `hints`.
///
/// Paths are relative to the canonical root, de-duplicated, and without the
/// ones `skipped` accepts. A rescan flag or a watcher error calls `overflow`.
///
/// # Errors
///
/// When the root cannot be canonicalized, the native watcher cannot be
/// created or cannot watch it, or the thread cannot start.
pub fn spawn(
    root: &Path,
    skipped: impl Fn(&RelPath) -> bool + Send + 'static,
    hints: Sender<Vec<RelPath>>,
    overflow: impl Fn() + Send + 'static,
) -> anyhow::Result<WatchHandle> {
    let root = root
        .canonicalize()
        .with_context(|| format!("canonicalizing {}", root.display()))?;
    let (tx, rx) = mpsc::channel();
    let event_tx = tx.clone();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = event_tx.send(Input::Event(event));
    })
    .context("creating the filesystem watcher")?;
    watcher
        .watch(&root, RecursiveMode::Recursive)
        .with_context(|| format!("watching {}", root.display()))?;
    let thread = std::thread::Builder::new()
        .name("brain-sync-watch".to_owned())
        .spawn(move || {
            run(&rx, &Filter { root, skipped }, &hints, &overflow);
        })
        .context("starting the watcher thread")?;
    Ok(WatchHandle {
        watcher: Some(watcher),
        stop: tx,
        thread: Some(thread),
    })
}

struct Filter<S> {
    root: PathBuf,
    skipped: S,
}

impl<S: Fn(&RelPath) -> bool> Filter<S> {
    /// `path` relative to the root, or `None` when it is the root itself,
    /// outside it, skipped, or not a valid `RelPath`.
    fn relative(&self, path: &Path) -> Option<RelPath> {
        let rel = relative_to(&self.root, path)?;
        (!(self.skipped)(&rel)).then_some(rel)
    }
}

/// A path under `root` as a `RelPath`. Pure.
fn relative_to(root: &Path, path: &Path) -> Option<RelPath> {
    let inner = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for component in inner.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?),
            _ => return None,
        }
    }
    RelPath::new(&parts.join("/")).ok()
}

/// False for an access that cannot change a file: an open, a read, or a
/// close after reading. inotify reports those, and every read would become
/// a hint. A close after writing, and every other kind, is hinted. Pure.
fn changes_content(kind: EventKind) -> bool {
    !matches!(kind, EventKind::Access(access) if access != AccessKind::Close(AccessMode::Write))
}

/// One batch being collected: the paths so far, and whether it overflowed.
#[derive(Default)]
struct Batch {
    paths: BTreeSet<RelPath>,
    overflow: bool,
    /// The first watcher error of this batch, for the log.
    error: Option<String>,
}

impl Batch {
    fn add<S: Fn(&RelPath) -> bool>(
        &mut self,
        filter: &Filter<S>,
        event: notify::Result<notify::Event>,
    ) {
        match event {
            Ok(event) => {
                if event.need_rescan() {
                    self.overflow = true;
                }
                if changes_content(event.kind) {
                    self.paths
                        .extend(event.paths.iter().filter_map(|path| filter.relative(path)));
                }
            }
            Err(error) => {
                self.overflow = true;
                if self.error.is_none() {
                    self.error = Some(error.to_string());
                }
            }
        }
    }
}

fn run<S: Fn(&RelPath) -> bool>(
    rx: &Receiver<Input>,
    filter: &Filter<S>,
    hints: &Sender<Vec<RelPath>>,
    overflow: &impl Fn(),
) {
    while let Ok(Input::Event(first)) = rx.recv() {
        let mut batch = Batch::default();
        batch.add(filter, first);
        let deadline = Instant::now() + BATCH;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match rx.recv_timeout(left) {
                Ok(Input::Event(event)) => batch.add(filter, event),
                Ok(Input::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => break,
            }
        }
        if batch.overflow {
            match &batch.error {
                Some(error) => crate::logging::log(format!(
                    "sync v2 watch: the watcher reported an error ({error}); requesting a reconcile"
                )),
                None => crate::logging::log(
                    "sync v2 watch: the watcher asked for a rescan; requesting a reconcile",
                ),
            }
            overflow();
        }
        if !batch.paths.is_empty() && hints.send(batch.paths.into_iter().collect()).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
