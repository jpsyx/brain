use super::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Counts renders; fails the first `failures` of them.
#[derive(Clone, Default)]
struct Counting {
    calls: Arc<Mutex<usize>>,
    failures: usize,
}

impl Reconciler for Counting {
    fn reconcile(&mut self) -> Result<()> {
        let calls = {
            let mut calls = self
                .calls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *calls += 1;
            *calls
        };
        if calls <= self.failures {
            anyhow::bail!("the skills install lock stayed busy");
        }
        Ok(())
    }
}

impl Counting {
    fn failing(failures: usize) -> Self {
        Self {
            failures,
            ..Self::default()
        }
    }

    fn count(&self) -> usize {
        *self
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn paths(list: &[&str]) -> Vec<RelPath> {
    list.iter()
        .map(|path| RelPath::new(path).expect("a path"))
        .collect()
}

fn due(state: &Path) -> bool {
    Marker::new(state).pending()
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
    let state = tempfile::tempdir().expect("a state directory");
    let counting = Counting::default();
    let hooks = Hooks::spawn(state.path(), counting.clone()).expect("the hook");
    hooks.applied(&paths(&["notes/a.md"]));
    hooks.applied(&paths(&[".config/extensions/todo.md"]));
    hooks.applied(&paths(&[".config/plugins/mine/SKILL.md", "notes/b.md"]));
    hooks.settled();
    hooks.settled();
    hooks.applied(&paths(&[".config/extensions/todo.md"]));
    hooks.settled();
    drop(hooks);
    assert_eq!(counting.count(), 2, "one per settled pass that applied one");
    assert!(!due(state.path()));
}

#[test]
fn applied_ordinary_paths_trigger_none() {
    let state = tempfile::tempdir().expect("a state directory");
    let counting = Counting::default();
    let hooks = Hooks::spawn(state.path(), counting.clone()).expect("the hook");
    hooks.applied(&paths(&[
        "notes/a.md",
        "tasks/tasks.csv",
        ".config/config.json",
    ]));
    hooks.settled();
    hooks.settled();
    drop(hooks);
    assert_eq!(counting.count(), 0);
    assert!(!due(state.path()));
}

/// Scenario 1: the runner stopped after a skill source was applied and
/// before its pass settled. The next runner renders at start.
#[test]
fn a_runner_stopped_before_its_pass_settled_renders_at_the_next_start() {
    let state = tempfile::tempdir().expect("a state directory");
    let first = Counting::default();
    let hooks = Hooks::spawn(state.path(), first.clone()).expect("the hook");
    hooks.applied(&paths(&[".config/extensions/todo.md"]));
    drop(hooks);
    assert_eq!(first.count(), 0, "nothing runs before the pass settles");
    assert!(due(state.path()), "the due render survives the stop");

    let next = Counting::default();
    drop(Hooks::spawn(state.path(), next.clone()).expect("the next hook"));
    assert_eq!(next.count(), 1);
    assert!(!due(state.path()));
}

/// Scenario 2: a crash interrupted the install of a skill source; the next
/// engine finishes it while it opens, before the hook is installed, and
/// reports it with its first step.
#[test]
fn an_install_recovered_at_open_is_rendered() {
    use brain_sync::testing::{CrashPoint, Hooks as EngineHooks, ManualClock, MemoryRemote};
    use brain_sync::{EngineConfig, Work, WorkspaceId};

    let remote = MemoryRemote::new();
    let workspace = WorkspaceId(uuid::Uuid::new_v4());
    let config = |dir: &Path, hardware: &str| EngineConfig {
        workspace,
        root: dir.join("root"),
        state_dir: dir.join("state"),
        staging_dir: dir.join("staging"),
        hardware: hardware.to_owned(),
        actor: "member".to_owned(),
        excludes: Vec::new(),
        max_size: None,
        max_delete_percent: brain_sync::config::DEFAULT_MAX_DELETE_PERCENT,
        large_threshold: brain_sync::config::DEFAULT_LARGE_THRESHOLD,
        legacy_reuse: false,
        join_base: None,
        log: brain_sync::log::noop_sink(),
    };
    let open = |config: &EngineConfig| {
        std::fs::create_dir_all(&config.root).expect("a root");
        Engine::open(
            config.clone(),
            Box::new(remote.clone()),
            Vec::new(),
            Box::new(ManualClock::new(1_800_000_000_000)),
        )
        .expect("an engine")
    };
    let settle =
        |engine: &mut Engine| engine.run_until_settled(&Work::all(), Duration::from_secs(30));
    let a_dir = tempfile::tempdir().expect("Mac A");
    let b_dir = tempfile::tempdir().expect("Mac B");
    let (a_config, b_config) = (config(a_dir.path(), "hw-a"), config(b_dir.path(), "hw-b"));
    let mut a = open(&a_config);
    let mut b = open(&b_config);
    let source = a_config.root.join(".config/extensions/todo.md");
    std::fs::create_dir_all(source.parent().expect("a parent")).expect("the extensions");
    std::fs::write(&source, "[todo:anchors]\nfrom Mac A\n").expect("a source");
    std::fs::File::options()
        .write(true)
        .open(&source)
        .and_then(|file| {
            file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_763_500_000))
        })
        .expect("an mtime well before the clock");
    settle(&mut a).expect("A publishes");
    b.set_test_hooks(EngineHooks {
        crash_at: Some(CrashPoint::AfterSwap),
        ..EngineHooks::default()
    });
    assert!(settle(&mut b).is_err(), "B crashes inside the install");
    drop(b);

    let counting = Counting::default();
    let hooks = Hooks::spawn(&b_config.state_dir, counting.clone()).expect("the hook");
    let mut b = open(&b_config);
    hooks.install(&mut b);
    settle(&mut b).expect("B settles");
    drop(b);
    assert_eq!(counting.count(), 1);
    assert!(!due(&b_config.state_dir));
}

/// Scenario 3: the render failed (a lock timeout, an IO error). It runs
/// again on the next settled pass, and survives a stop until it succeeds.
#[test]
fn a_failed_render_is_retried_on_the_next_settled_pass_and_after_a_stop() {
    let state = tempfile::tempdir().expect("a state directory");
    let counting = Counting::failing(2);
    let hooks = Hooks::spawn(state.path(), counting.clone()).expect("the hook");
    hooks.applied(&paths(&[".config/plugins/mine/SKILL.md"]));
    hooks.settled();
    hooks.settled();
    drop(hooks);
    assert_eq!(
        counting.count(),
        2,
        "the failure is retried on the next pass"
    );
    assert!(due(state.path()), "the second failure stays due");

    let next = Counting::default();
    drop(Hooks::spawn(state.path(), next.clone()).expect("the next hook"));
    assert_eq!(next.count(), 1);
    assert!(!due(state.path()));
}

#[test]
fn a_source_applied_during_a_render_is_rendered_by_the_next_pass() {
    let state = tempfile::tempdir().expect("a state directory");
    let marker = Marker::new(state.path());
    marker.set().expect("a due render");
    marker.begin().expect("running");
    marker.set().expect("a source arrives meanwhile");
    marker.done().expect("the first render succeeds");
    assert!(marker.pending(), "the later source is still due");
}

#[test]
fn dropping_the_hook_returns_while_the_engine_still_holds_its_callbacks() {
    let state = tempfile::tempdir().expect("a state directory");
    let hooks = Hooks::spawn(state.path(), Counting::default()).expect("the hook");
    let engine_side = hooks.notifier.clone();
    let (dropped, returned) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        drop(hooks);
        let _ = dropped.send(());
    });
    returned
        .recv_timeout(Duration::from_secs(30))
        .expect("dropping the hook returned");
    engine_side.settled();
}

#[test]
fn a_render_a_crash_left_running_is_due_at_the_next_start() {
    let state = tempfile::tempdir().expect("a state directory");
    let marker = Marker::new(state.path());
    marker.set().expect("a due render");
    marker.begin().expect("running when the runner died");

    let next = Counting::default();
    drop(Hooks::spawn(state.path(), next.clone()).expect("the next hook"));
    assert_eq!(next.count(), 1);
    assert!(!due(state.path()));
    assert!(!state.path().join("skills-render.running").exists());
}

/// Scenario 4 (M5 review): the runner drops its engine before it releases
/// the election lock, and the hook goes with the engine it is installed in.
/// So a render still running has finished before a new runner can take the
/// lock and read the mark, and the two never both own `.running`.
#[test]
fn dropping_the_engine_waits_for_a_render_already_running() {
    use brain_sync::testing::{ManualClock, MemoryRemote};
    use brain_sync::{EngineConfig, WorkspaceId};
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Slow(Arc<AtomicBool>);
    impl Reconciler for Slow {
        fn reconcile(&mut self) -> Result<()> {
            std::thread::sleep(Duration::from_millis(300));
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    let dir = tempfile::tempdir().expect("a directory");
    let config = EngineConfig {
        workspace: WorkspaceId(uuid::Uuid::new_v4()),
        root: dir.path().join("root"),
        state_dir: dir.path().join("state"),
        staging_dir: dir.path().join("staging"),
        hardware: "hw".to_owned(),
        actor: "member".to_owned(),
        excludes: Vec::new(),
        max_size: None,
        max_delete_percent: brain_sync::config::DEFAULT_MAX_DELETE_PERCENT,
        large_threshold: brain_sync::config::DEFAULT_LARGE_THRESHOLD,
        legacy_reuse: false,
        join_base: None,
        log: brain_sync::log::noop_sink(),
    };
    std::fs::create_dir_all(&config.root).expect("a root");
    std::fs::create_dir_all(&config.state_dir).expect("a state directory");
    Marker::new(&config.state_dir)
        .set()
        .expect("a render left due");
    let finished = Arc::new(AtomicBool::new(false));
    let hooks = Hooks::spawn(&config.state_dir, Slow(Arc::clone(&finished))).expect("the hook");
    let mut engine = Engine::open(
        config.clone(),
        Box::new(MemoryRemote::new()),
        Vec::new(),
        Box::new(ManualClock::new(1_800_000_000_000)),
    )
    .expect("an engine");
    hooks.install(&mut engine);

    drop(engine);

    assert!(finished.load(Ordering::SeqCst), "the render finished first");
    assert!(!due(&config.state_dir));
    assert!(!config.state_dir.join("skills-render.running").exists());
}
