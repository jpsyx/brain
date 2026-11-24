//! What Brain does about the paths the runner installed.
//!
//! Plan unit M5.6, design 4.12 ("Skill sources from the other Mac"). The
//! engine reports the paths each step installed and each step that settled.
//! The callbacks only send them to a thread of their own, so the runner loop
//! never waits. That thread collects the paths, and when a pass settles
//! after one of them was a skill source it runs the skills reconciliation
//! once, under the skills install lock only. Nothing else happens here: the
//! TUI reloads its tasks from the status's `apply_generation`.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result};
use brain_sync::{Engine, RelPath};

use crate::logging::log;
use crate::workspace::WorkspaceContext;

/// The work a settled pass with applied skill sources runs.
pub trait Reconciler: Send + 'static {
    /// Re-renders the skill package from the sources now on disk.
    ///
    /// # Errors
    ///
    /// When the package cannot be published; the hook logs it, and the next
    /// launch or pass retries.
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
}

/// The applied-paths hook of one runner. Dropping it waits for a
/// reconciliation already running, once the engine is gone too.
pub struct Hooks {
    events: Option<Sender<Event>>,
    worker: Option<JoinHandle<()>>,
}

impl Hooks {
    /// Starts the hook's thread.
    ///
    /// # Errors
    ///
    /// When the thread cannot be started.
    pub fn spawn(reconciler: impl Reconciler) -> Result<Self> {
        let (events, received) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("sync-hooks".to_owned())
            .spawn(move || serve(&received, reconciler))
            .context("starting the sync hooks thread")?;
        Ok(Self {
            events: Some(events),
            worker: Some(worker),
        })
    }

    /// Connects the engine's callbacks to this hook.
    pub fn install(&self, engine: &mut Engine) {
        let Some(events) = &self.events else {
            return;
        };
        let applied = events.clone();
        engine.on_applied(Box::new(move |paths: &[RelPath]| {
            let _ = applied.send(Event::Applied(paths.iter().any(is_skill_source)));
        }));
        let settled = events.clone();
        engine.on_settled(Box::new(move || {
            let _ = settled.send(Event::Settled);
        }));
    }

    /// What the engine's `on_applied` reports.
    pub fn applied(&self, paths: &[RelPath]) {
        self.send(Event::Applied(paths.iter().any(is_skill_source)));
    }

    /// What the engine's `on_settled` reports.
    pub fn settled(&self) {
        self.send(Event::Settled);
    }

    fn send(&self, event: Event) {
        if let Some(events) = &self.events {
            let _ = events.send(event);
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        drop(self.events.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn serve(events: &Receiver<Event>, mut reconciler: impl Reconciler) {
    let mut due = false;
    for event in events {
        match event {
            Event::Applied(skills) => due |= skills,
            Event::Settled if std::mem::take(&mut due) => {
                log("sync hooks: skill sources arrived; reconciling the skill package");
                if let Err(error) = reconciler.reconcile() {
                    log(format!(
                        "sync hooks: skill reconciliation failed: {error:#}"
                    ));
                }
            }
            Event::Settled => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Counting(Arc<Mutex<usize>>);

    impl Reconciler for Counting {
        fn reconcile(&mut self) -> Result<()> {
            *self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
            Ok(())
        }
    }

    impl Counting {
        fn count(&self) -> usize {
            *self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }
    }

    fn paths(list: &[&str]) -> Vec<RelPath> {
        list.iter()
            .map(|path| RelPath::new(path).expect("a path"))
            .collect()
    }

    #[test]
    fn skill_sources_are_the_extension_and_plugin_trees() {
        for (path, source) in [
            (".config/extensions/todo.md", true),
            (".config/plugins/mine/SKILL.md", true),
            (".config/extensionsx/todo.md", false),
            (".config/config.json", false),
            ("notes/a.md", false),
            ("tasks/tasks.csv", false),
        ] {
            assert_eq!(
                is_skill_source(&RelPath::new(path).expect("a path")),
                source,
                "{path}"
            );
        }
    }

    #[test]
    fn applied_skill_sources_trigger_one_reconciliation_per_pass() {
        let counting = Counting::default();
        let hooks = Hooks::spawn(counting.clone()).expect("the hook");
        hooks.applied(&paths(&["notes/a.md"]));
        hooks.applied(&paths(&[".config/extensions/todo.md"]));
        hooks.applied(&paths(&[".config/plugins/mine/SKILL.md", "notes/b.md"]));
        hooks.settled();
        hooks.settled();
        hooks.applied(&paths(&[".config/extensions/todo.md"]));
        hooks.settled();
        drop(hooks);
        assert_eq!(counting.count(), 2, "one per settled pass that applied one");
    }

    #[test]
    fn applied_ordinary_paths_trigger_none() {
        let counting = Counting::default();
        let hooks = Hooks::spawn(counting.clone()).expect("the hook");
        hooks.applied(&paths(&[
            "notes/a.md",
            "tasks/tasks.csv",
            ".config/config.json",
        ]));
        hooks.settled();
        hooks.settled();
        drop(hooks);
        assert_eq!(counting.count(), 0);
    }

    #[test]
    fn nothing_runs_before_the_pass_settles() {
        let counting = Counting::default();
        let hooks = Hooks::spawn(counting.clone()).expect("the hook");
        hooks.applied(&paths(&[".config/extensions/todo.md"]));
        drop(hooks);
        assert_eq!(counting.count(), 0);
    }
}
