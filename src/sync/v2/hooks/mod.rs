//! What Brain does about the paths the runner installed.
//!
//! Plan unit M5.6, design 4.12 ("Skill sources from the other Mac"). The
//! engine reports the paths each step installed (including installs that
//! crash recovery finished) and each step that settled. When an applied
//! path is a skill source, the callback writes a durable mark in the v2
//! state directory (`marker.rs`); everything else goes to a thread of the
//! hook's own, so the runner loop never waits. That thread runs the skills
//! reconciliation once per settled pass while the mark says one is due,
//! under the skills install lock only, and at start when a stopped or
//! crashed runner left one due. A failed render keeps the mark and runs
//! again on the next settled pass. Nothing else happens here: the TUI
//! reloads its tasks from the status's `apply_generation`.

mod marker;

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result};
use brain_sync::{Engine, RelPath};

use crate::logging::log;
use crate::workspace::WorkspaceContext;
use marker::Marker;

/// The work a settled pass with applied skill sources runs.
pub trait Reconciler: Send + 'static {
    /// Re-renders the skill package from the sources now on disk.
    ///
    /// # Errors
    ///
    /// When the package cannot be published; the hook logs it and keeps the
    /// render due, so the next settled pass, or the next runner, retries.
    fn reconcile(&mut self) -> Result<()>;
}

/// The reconciliation a legacy pull runs after it received files.
pub struct SkillsReconciler(pub WorkspaceContext);

impl Reconciler for SkillsReconciler {
    fn reconcile(&mut self) -> Result<()> {
        crate::skills::reconcile::after_receive(&self.0)
    }
}

/// Whether the skills pipeline reads `path` as a source: a file under the
/// workspace's extensions or plugins directory.
#[must_use]
pub fn is_skill_source(path: &RelPath) -> bool {
    let sources = crate::skills::reconcile::sources(Path::new(""));
    [sources.extensions_dir, sources.plugins_dir]
        .into_iter()
        .flatten()
        .any(|dir| Path::new(path.as_str()).starts_with(dir))
}

enum Event {
    Applied(bool),
    Settled,
    Stop,
}

/// What the engine's callbacks hold: a way to the hook's thread, and the
/// durable mark.
#[derive(Clone)]
struct Notifier {
    events: Sender<Event>,
    marker: Marker,
}

impl Notifier {
    fn applied(&self, paths: &[RelPath]) {
        let skills = paths.iter().any(is_skill_source);
        if skills && let Err(error) = self.marker.set() {
            log(format!(
                "sync hooks: recording a due skill render failed: {error}"
            ));
        }
        let _ = self.events.send(Event::Applied(skills));
    }

    fn settled(&self) {
        let _ = self.events.send(Event::Settled);
    }
}

/// The applied-paths hook of one runner. Dropping it stops its thread after
/// the events already sent, waiting for a reconciliation already running,
/// even while the engine still holds its callbacks.
pub struct Hooks {
    notifier: Notifier,
    worker: Option<JoinHandle<()>>,
}

impl Hooks {
    /// Starts the hook's thread for the runner whose state directory is
    /// `state_dir`. The thread first runs a render a previous runner left
    /// due.
    ///
    /// # Errors
    ///
    /// When the thread cannot be started.
    pub fn spawn(state_dir: &Path, reconciler: impl Reconciler) -> Result<Self> {
        let (events, received) = mpsc::channel();
        let marker = Marker::new(state_dir);
        // Read here, so only what a previous runner left is due at start.
        if let Err(error) = marker.restore() {
            log(format!(
                "sync hooks: reading the due skill render failed: {error}"
            ));
        }
        let left_due = marker.pending();
        let served = marker.clone();
        let worker = thread::Builder::new()
            .name("sync-hooks".to_owned())
            .spawn(move || serve(&received, &served, left_due, reconciler))
            .context("starting the sync hooks thread")?;
        Ok(Self {
            notifier: Notifier { events, marker },
            worker: Some(worker),
        })
    }

    /// Connects the engine's callbacks to this hook and gives the engine the
    /// hook, so dropping the engine stops it. The runner drops its engine
    /// before it releases the election lock, so a render still running ends
    /// before a new runner can take the lock and read the mark (M5 review).
    pub fn install(self, engine: &mut Engine) {
        let applied = self.notifier.clone();
        engine.on_applied(Box::new(move |paths: &[RelPath]| applied.applied(paths)));
        engine.on_settled(Box::new(move || self.settled()));
    }

    /// What the engine's `on_applied` reports.
    pub fn applied(&self, paths: &[RelPath]) {
        self.notifier.applied(paths);
    }

    /// What the engine's `on_settled` reports.
    pub fn settled(&self) {
        self.notifier.settled();
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        let _ = self.notifier.events.send(Event::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn serve(
    events: &Receiver<Event>,
    marker: &Marker,
    left_due: bool,
    mut reconciler: impl Reconciler,
) {
    // Also due when the mark could not be written.
    let mut due = false;
    if left_due {
        render(marker, &mut due, &mut reconciler);
    }
    for event in events {
        match event {
            Event::Applied(skills) => due |= skills,
            Event::Settled if due || marker.pending() => render(marker, &mut due, &mut reconciler),
            Event::Settled => {}
            Event::Stop => return,
        }
    }
}

fn render(marker: &Marker, due: &mut bool, reconciler: &mut impl Reconciler) {
    log("sync hooks: skill sources arrived; reconciling the skill package");
    if let Err(error) = marker.begin() {
        log(format!(
            "sync hooks: marking the skill render failed: {error}"
        ));
    }
    *due = false;
    let outcome = match reconciler.reconcile() {
        Ok(()) => marker.done(),
        Err(error) => {
            log(format!(
                "sync hooks: skill reconciliation failed; retrying on the next pass: {error:#}"
            ));
            *due = true;
            marker.failed()
        }
    };
    if let Err(error) = outcome {
        log(format!(
            "sync hooks: updating the due skill render failed: {error}"
        ));
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
