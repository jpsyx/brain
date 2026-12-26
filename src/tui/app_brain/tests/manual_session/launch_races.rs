use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use fs2::FileExt as _;

use super::*;
use crate::agent::{
    AgentError, AgentTransport, ChildExitObservation, InputSequence, LaunchSpec, compiled_fixture,
};
use crate::pty_pane::PtyPane;
use crate::tui::state::{PendingLaunchOutcome, PendingLaunchTarget};

#[test]
fn drained_stale_outcome_is_fenced_after_close_or_reopen_between_poll_and_dispatch() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();

    let gen1 = app
        .brain
        .schedule_pending_launch(PendingLaunchTarget::Main, |_| {
            Ok(PendingLaunchOutcome::Unit)
        })
        .expect("schedule gen1");

    // Wait for worker to finish and drain from table.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut drained = Vec::new();
    while Instant::now() < deadline && drained.is_empty() {
        drained = app.brain.poll_pending_launches();
        if drained.is_empty() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert_eq!(drained.len(), 1);
    assert_eq!(drained[0].generation, gen1);

    // Close / reopen Main between poll_ready and dispatch, and set a newer status error.
    app.brain.cancel_pending_target(&PendingLaunchTarget::Main);
    let gen2 = app
        .brain
        .schedule_pending_launch(PendingLaunchTarget::Main, |_| {
            Ok(PendingLaunchOutcome::Unit)
        })
        .expect("schedule gen2");
    assert_ne!(gen1, gen2);
    app.status.set_error("newer alert must survive".to_owned());

    // Dispatching the stale drained outcome (even if turned into an Err) must be a no-op.
    let mut stale = drained.pop().unwrap();
    stale.outcome = Err(AgentError::Frontend("stale error must not overwrite".to_owned()));
    app.dispatch_authorized_pending_launch(stale);
    assert_eq!(
        app.status.error(),
        Some("newer alert must survive"),
        "stale drained outcome must never overwrite a newer alert"
    );
    app.cancel_pending_launches();
}

#[test]
fn checked_generation_exhaustion_fails_closed_at_u64_max() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.set_next_pending_generation_for_test(u64::MAX);

    let err = app
        .brain
        .schedule_pending_launch(PendingLaunchTarget::Main, |_| {
            Ok(PendingLaunchOutcome::Unit)
        })
        .expect_err("exhausted generation must fail closed");
    assert!(
        err.to_string().contains("launch generation exhausted"),
        "unexpected error: {err}"
    );
}

#[test]
fn canceled_unfinished_workers_stay_retained_and_drain_without_blocking() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();

    let gate = Arc::new(Barrier::new(2));
    let worker_gate = Arc::clone(&gate);
    let _gen = app
        .brain
        .schedule_pending_launch(PendingLaunchTarget::Main, move |_cancel| {
            worker_gate.wait();
            Ok(PendingLaunchOutcome::Unit)
        })
        .expect("schedule blocked worker");

    app.brain.cancel_pending_target(&PendingLaunchTarget::Main);
    assert_eq!(
        app.brain.retired_pending_worker_count(),
        1,
        "unfinished canceled worker must be retained in RetiredWorkers"
    );

    gate.wait();
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && app.brain.retired_pending_worker_count() > 0 {
        app.poll_pending_launches();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        app.brain.retired_pending_worker_count(),
        0,
        "finished retired worker must drain non-blockingly"
    );
}

#[test]
fn pty_pane_exit_observation_distinguishes_clean_exit_failed_exit_and_unspawned() {
    let unspawned = PtyPane::new(24, 80);
    assert_eq!(unspawned.exit_observation(), ChildExitObservation::Unknown);

    let tmp = tempfile::tempdir().unwrap();
    let ok_pane = PtyPane::spawn_shell_command_with_env("exit 0", &[], tmp.path(), 24, 80)
        .expect("spawn exit 0");
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && ok_pane.exit_observation() == ChildExitObservation::Running {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        ok_pane.exit_observation(),
        ChildExitObservation::Exited { success: true }
    );

    let fail_pane = PtyPane::spawn_shell_command_with_env("exit 1", &[], tmp.path(), 24, 80)
        .expect("spawn exit 1");
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && fail_pane.exit_observation() == ChildExitObservation::Running
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fail_pane.exit_observation(),
        ChildExitObservation::Exited { success: false }
    );
}

struct PostSpawnSwapFailShutdownTransport {
    link: std::path::PathBuf,
    replacement: std::path::PathBuf,
    fail_shutdown: Arc<AtomicBool>,
}

impl AgentTransport for PostSpawnSwapFailShutdownTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        let tmp_link = self.link.with_extension("swap");
        let _ = std::fs::remove_file(&tmp_link);
        symlink(&self.replacement, &tmp_link).unwrap();
        std::fs::rename(&tmp_link, &self.link).unwrap();
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        true
    }

    fn child_pid(&self) -> Option<u32> {
        Some(999_997)
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        if self.fail_shutdown.load(Ordering::SeqCst) {
            Err(AgentError::Frontend("forced shutdown failure".to_owned()))
        } else {
            Ok(())
        }
    }
}

#[test]
fn d48_m2_f4_app_manual_and_skill_retain_unstopped_controller_lock_and_mapping_until_shutdown_succeeds()
{
    let tmp = tempfile::tempdir().unwrap();
    let good = compiled_fixture::fake_codex_bin();
    let bad_script = tmp.path().join("bad-codex-0179.sh");
    std::fs::write(&bad_script, "#!/bin/sh\necho 'codex-cli 0.177.0'\n").unwrap();
    std::fs::set_permissions(&bad_script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bad = compiled_fixture::wrap_script(tmp.path(), "bad-codex-d48", &bad_script, &[]);
    let link = tmp.path().join("codex-d48-link");
    symlink(good, &link).unwrap();

    let cli = Cli::parse_from(["tasks"]);
    let mut app = fixtures::test_app_with_agent_command(
        &tmp,
        &cli,
        AgentKind::Codex,
        &link.display().to_string(),
    );
    let fail_shutdown = Arc::new(AtomicBool::new(true));
    app.brain
        .replace_brain_transport(Box::new(PostSpawnSwapFailShutdownTransport {
            link: link.clone(),
            replacement: bad.clone(),
            fail_shutdown: Arc::clone(&fail_shutdown),
        }));

    // 1. Trigger post-spawn recheck failure + repeated shutdown failure via real App::open_or_focus_brain.
    assert!(!app.open_or_focus_brain(None));
    assert!(
        app.brain.has_retained_cleanups(),
        "App must retain the unstopped controller instead of dropping it"
    );

    // Bundle owner.lock MUST still be held exclusively on disk.
    let launches_dir = app.context.workspace().paths().launches_dir();
    let bundle_dir = std::fs::read_dir(&launches_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .next()
        .expect("live bundle directory must remain on disk");
    let lock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(bundle_dir.join("owner.lock"))
        .expect("open owner.lock");
    assert!(
        lock_file.try_lock_exclusive().is_err(),
        "exclusive owner.lock must stay held while retained controller shutdown is failing"
    );
    drop(lock_file);

    // Main's brain_sessions row MUST still hold locked_pid > 0 (not prematurely released).
    let conn = rusqlite::Connection::open(app.context.state_db_path()).expect("db conn");
    let locked_before: Option<i64> = conn
        .query_row("SELECT locked_pid FROM brain_sessions LIMIT 1", [], |r| {
            r.get(0)
        })
        .expect("locked_pid before cleanup");
    assert!(
        locked_before.is_some_and(|pid| pid > 0),
        "DB lock must not be released while child shutdown is still failing, got: {locked_before:?}"
    );

    // 2. Restore symlink and verify duplicate Main launch is REFUSED while cleanup is pending.
    let tmp_link = tmp.path().join("codex-d48-restore");
    symlink(good, &tmp_link).unwrap();
    std::fs::rename(&tmp_link, &link).unwrap();
    let second_recording = fixtures::TransportRecording::default();
    app.brain.replace_brain_transport(second_recording.transport());
    assert!(!app.open_or_focus_brain(None));
    assert!(
        second_recording.launch_specs().is_empty(),
        "duplicate Main launch must not spawn while prior cleanup is pending"
    );
    assert!(
        app.status
            .error()
            .is_some_and(|msg| msg.contains("cleanup is still pending")),
        "expected pending-cleanup error, got: {:?}",
        app.status.error()
    );

    // 3. Allow shutdown to succeed and tick poll_pending_launches -> bundle + DB lock cleaned ONCE.
    fail_shutdown.store(false, Ordering::SeqCst);
    app.poll_pending_launches();
    assert!(
        !app.brain.has_retained_cleanups(),
        "retained controller must clear once shutdown succeeds"
    );
    assert!(
        !bundle_dir.exists(),
        "bundle directory must be removed after confirmed shutdown"
    );
    let remaining_sessions: i64 = conn
        .query_row("SELECT COUNT(*) FROM brain_sessions", [], |r| r.get(0))
        .expect("count brain_sessions after fresh main rollback");
    assert_eq!(
        remaining_sessions, 0,
        "first fresh Main post-spawn failure must roll back its never-started brain_sessions row once shutdown succeeds"
    );
    let remaining_manual: i64 = conn
        .query_row("SELECT COUNT(*) FROM manual_sessions", [], |r| r.get(0))
        .expect("count manual_sessions after fresh main rollback");
    assert_eq!(
        remaining_manual, 0,
        "first fresh Main post-spawn failure must roll back its never-started manual_sessions row once shutdown succeeds"
    );

    // 4. Skill session post-spawn failed shutdown also retains controller + owner.lock
    //    keyed by SkillSessionKey so duplicate skill launches are blocked until shutdown succeeds.
    let skill_fail = Arc::new(AtomicBool::new(true));
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain
        .replace_session_transport(Box::new(PostSpawnSwapFailShutdownTransport {
            link,
            replacement: bad,
            fail_shutdown: Arc::clone(&skill_fail),
        }));
    app.open_triage_tab();
    assert!(
        app.brain.has_retained_cleanups(),
        "Skill post-spawn failed shutdown must retain unstopped controller"
    );
    app.open_triage_tab();
    assert!(
        app.brain
            .skill_session_id(crate::skill_session::SkillSessionKey::DailyTriage)
            .is_none(),
        "duplicate skill launch for the same SkillSessionKey must be blocked while cleanup is pending"
    );
    let skill_bundle = std::fs::read_dir(&launches_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .next()
        .expect("skill bundle must remain on disk");
    let skill_lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(skill_bundle.join("owner.lock"))
        .expect("open skill owner.lock");
    assert!(
        skill_lock.try_lock_exclusive().is_err(),
        "skill owner.lock must stay exclusively held while shutdown fails"
    );
    drop(skill_lock);

    skill_fail.store(false, Ordering::SeqCst);
    app.poll_pending_launches();
    assert!(!app.brain.has_retained_cleanups());
    assert!(!skill_bundle.exists());
}
