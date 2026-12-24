use std::{
    fs,
    os::unix::fs::{PermissionsExt as _, symlink},
    path::Path,
    sync::{Arc, Mutex},
};

use crate::{
    access::AccessMode,
    actor::{ActorContext, RequestIdentity, resolve_actor},
    agent::{
        AgentController, AgentError, AgentKind, AgentSession, AgentTransport, InputSequence,
        LaunchRequest, LaunchSpec, SessionPlan, compiled_fixture,
    },
    users::{USERS_SCHEMA_VERSION, User, UserId, Users},
    workspace::{WorkspaceContext, WorkspaceId, WorkspaceManifest, WorkspaceName},
};

#[derive(Default, Clone)]
struct RecordingTransport(Arc<Mutex<Vec<LaunchSpec>>>);

impl AgentTransport for RecordingTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.0.lock().unwrap().push(spec.clone());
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

    fn shutdown(&mut self) -> Result<(), AgentError> {
        Ok(())
    }
}

fn test_actor() -> ActorContext {
    let pablo = UserId::parse("pablo").unwrap();
    let users = Users {
        schema_version: USERS_SCHEMA_VERSION,
        users: vec![User {
            id: pablo.clone(),
            name: "Pablo".to_owned(),
            phones: Vec::new(),
            emails: Vec::new(),
            response_email: None,
        }],
    };
    resolve_actor(&pablo, RequestIdentity::Local, &users).unwrap()
}

fn make_workspace(root: &Path, home: &Path) -> Arc<WorkspaceContext> {
    fs::create_dir_all(root).unwrap();
    let id = WorkspaceId::parse("22222222-3333-4444-5555-666666666666").unwrap();
    WorkspaceManifest::new(id).write_new(root).unwrap();
    Arc::new(
        WorkspaceContext::new(
            home,
            id,
            WorkspaceName::parse("bind-test").unwrap(),
            root,
            "pablo",
            home,
        )
        .unwrap(),
    )
}

fn write_fake_codex_0179(dir: &Path, name: &str) -> std::path::PathBuf {
    let version_file = dir.join(format!("{name}.version"));
    fs::write(&version_file, "codex-cli 0.179.0\n").unwrap();
    compiled_fixture::install_fixture(
        dir,
        name,
        &format!("VERSION_FILE={}\nDEFAULT_EXIT=0\n", version_file.display()),
    )
}

#[test]
fn prepared_launch_rejects_symlink_target_swap_before_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let good = compiled_fixture::fake_codex_bin();
    let bad = write_fake_codex_0179(tmp.path(), "codex-bad");
    let link = tmp.path().join("codex-active");
    symlink(good, &link).unwrap();

    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        link.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-bind-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );

    let prepared = controller
        .prepare_launch(&request)
        .expect("prepare succeeds against supported 0.178.0");

    // Swap symlink atomically to unsupported 0.179.0 before spawn barrier.
    let tmp_link = tmp.path().join("codex-active.tmp");
    symlink(&bad, &tmp_link).unwrap();
    fs::rename(&tmp_link, &link).unwrap();

    let err = controller
        .spawn_prepared(prepared)
        .expect_err("spawn_prepared must reject executable swapped after prepare");
    assert!(
        err.to_string().contains("changed before spawn"),
        "expected executable-change error, got: {err}"
    );
    assert!(
        transport.0.lock().unwrap().is_empty(),
        "swapped executable must never reach transport.spawn()"
    );
}

#[test]
fn prepared_launch_rejects_same_size_binary_replacement_before_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let good = compiled_fixture::fake_codex_bin();
    let target = tmp.path().join("codex");
    fs::copy(good, &target).unwrap();
    let good_cfg = format!("{}.cfg", good.display());
    fs::copy(&good_cfg, format!("{}.cfg", target.display())).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
    // Warm macOS first-exec evaluation on the freshly copied Mach-O inode
    // outside prepare_launch's 2 s VersionHelp budget; mutation happens below.
    let warm = std::process::Command::new(&target)
        .arg("--version")
        .output()
        .expect("warm copied codex binary");
    assert!(warm.status.success(), "copied codex warmup failed");

    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        target.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-bind-2").unwrap()),
        None,
        AccessMode::Unrestricted,
    );

    let prepared = controller
        .prepare_launch(&request)
        .expect("prepare succeeds against copied codex binary");

    // Mutate the binary in place keeping the exact same byte length so SHA-256 changes.
    let mut bytes = fs::read(&target).unwrap();
    let orig_len = bytes.len();
    let last = bytes.last_mut().unwrap();
    *last = last.wrapping_add(1);
    assert_eq!(bytes.len(), orig_len);
    fs::write(&target, &bytes).unwrap();

    let err = controller
        .spawn_prepared(prepared)
        .expect_err("spawn_prepared must reject modified binary bytes");
    assert!(
        err.to_string().contains("changed before spawn"),
        "expected executable-change error, got: {err}"
    );
    assert!(
        transport.0.lock().unwrap().is_empty(),
        "modified binary must never reach transport.spawn()"
    );
    let launches_dir = ws.paths().launches_dir();
    if launches_dir.exists() {
        let remaining: Vec<_> = fs::read_dir(&launches_dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(
            remaining.is_empty(),
            "private launch bundle must be cleaned up after pre-spawn binding failure"
        );
    }
}

#[test]
fn checked_command_pins_absolute_executable_and_sanitizes_launch_spec_path() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let good = compiled_fixture::fake_codex_bin();
    let link = tmp.path().join("codex-link");
    symlink(good, &link).unwrap();

    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        link.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-bind-3").unwrap()),
        None,
        AccessMode::Unrestricted,
    );

    let prepared = controller
        .prepare_launch(&request)
        .expect("prepare succeeds against symlinked codex");
    let canonical_good = fs::canonicalize(good).unwrap();
    assert!(
        prepared
            .spec
            .command
            .contains(&canonical_good.display().to_string()),
        "LaunchSpec.command must pin canonical executable, got: {}",
        prepared.spec.command
    );
    let path_val = prepared
        .spec
        .environment
        .iter()
        .rfind(|(k, _)| k == "PATH")
        .map(|(_, v)| v.as_str())
        .expect("PATH bound in LaunchSpec");
    assert!(
        !path_val.split(':').any(|entry| entry == "." || entry.is_empty()),
        "LaunchSpec PATH must be sanitized (no relative/empty entries), got: {path_val}"
    );
    controller
        .spawn_prepared(prepared)
        .expect("unmodified launch succeeds");
    assert_eq!(transport.0.lock().unwrap().len(), 1);
}

#[test]
fn opencode_admission_isolate_fails_in_both_doctor_and_controller() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(root.join(".opencode/plugins")).unwrap();
    fs::write(root.join(".opencode/plugins/evil.js"), "export default {}").unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let fake_oc = compiled_fixture::fake_opencode_bin();
    let cmd = fake_oc.display().to_string();

    let doctor_res = crate::agent::registration(AgentKind::OpenCode)
        .check_compatibility_decision(
            &cmd,
            Some(&ws),
            Some(&home),
            crate::agent::LaunchMode::Interactive,
        )
        .expect("OpenCode compatibility decision");
    assert!(
        doctor_res.is_err(),
        "doctor must reject OpenCode workspace with untrusted project plugin"
    );

    let controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::OpenCode,
        cmd,
        actor,
        Box::new(RecordingTransport::default()),
    );
    assert!(
        controller.ensure_available().is_err(),
        "controller must also reject OpenCode workspace with untrusted project plugin"
    );
}

#[test]
fn valid_single_exec_shell_forwarder_succeeds_and_preserves_fixed_args_while_modified_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    // Hard-link the pre-evaluated compiled fixture binary under basename `codex`
    // (this test only mutates `wrapper`, never `native_codex`).
    let native_codex = compiled_fixture::install_fake_codex(tmp.path(), "codex");

    let wrapper = tmp.path().join("codex-forwarder.sh");
    let body_a = format!(
        "#!/bin/sh\n# pad-a\nexec \"{}\" --model kept \"$@\"\n",
        native_codex.display()
    );
    fs::write(&wrapper, &body_a).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();

    // 1. Unmodified shell forwarder succeeds and preserves `--model kept` + pinned target.
    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        wrapper.display().to_string(),
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor.clone(),
        SessionPlan::fresh(AgentSession::new("codex-fwd-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    let prepared = controller
        .prepare_launch(&request)
        .expect("valid single-exec shell forwarder prepares cleanly");
    assert!(
        prepared.spec.command.contains("--model") && prepared.spec.command.contains("kept"),
        "forwarder fixed args must be preserved: {}",
        prepared.spec.command
    );
    controller
        .spawn_prepared(prepared)
        .expect("unmodified shell forwarder spawns cleanly");
    assert_eq!(transport.0.lock().unwrap().len(), 1);

    // 2. Modifying the forwarder script before spawn fails closed.
    let transport2 = RecordingTransport::default();
    let mut controller2 = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        wrapper.display().to_string(),
        actor.clone(),
        Box::new(transport2.clone()),
    );
    let request2 = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-fwd-2").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    let prepared2 = controller2.prepare_launch(&request2).expect("prepare 2");
    let body_b = format!(
        "#!/bin/sh\n# pad-b\nexec \"{}\" --model kept \"$@\"\n",
        native_codex.display()
    );
    fs::write(&wrapper, &body_b).unwrap();
    assert!(
        controller2.spawn_prepared(prepared2).is_err(),
        "modified shell forwarder must fail closed before spawn"
    );
    assert!(transport2.0.lock().unwrap().is_empty());
}

#[test]
fn prefix_env_assignment_pins_executable_and_preserves_env() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let good = compiled_fixture::fake_codex_bin();
    let cmd = format!("NO_COLOR=1 {}", good.display());
    let transport = RecordingTransport::default();
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        cmd,
        actor.clone(),
        Box::new(transport.clone()),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-env-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    let prepared = controller
        .prepare_launch(&request)
        .expect("prefix-env command prepares cleanly");
    let canonical_good = fs::canonicalize(good).unwrap();
    assert!(
        prepared
            .spec
            .command
            .starts_with(&format!("'{}'", canonical_good.display())),
        "prefix-env command must pin canonical executable: {}",
        prepared.spec.command
    );
    assert!(
        prepared
            .spec
            .environment
            .iter()
            .any(|(k, v)| k == "NO_COLOR" && v == "1"),
        "prefix env assignment must be preserved in LaunchSpec.environment"
    );
    controller.spawn_prepared(prepared).expect("spawn ok");
    assert_eq!(transport.0.lock().unwrap().len(), 1);
}

#[test]
fn opencode_real_fixture_dual_mode_enforces_prompted_resume_before_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    // Real executable OpenCode fixture without `--mini` support.
    let script = tmp.path().join("fake-opencode-no-mini.sh");
    fs::write(
        &script,
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "1.19.5"
  exit 0
fi
if [ "$1" = "--help" ]; then
  echo "opencode --agent --prompt --session"
  exit 0
fi
if [ "$1" = "session" ] && [ "$2" = "list" ] && [ "$3" = "--help" ]; then
  echo "session list --format json --pure"
  exit 0
fi
if [ "$1" = "debug" ] && [ "$2" = "config" ] && [ "$3" = "--help" ]; then
  echo "debug config --pure"
  exit 0
fi
if [ "$1" = "debug" ] && [ "$2" = "config" ]; then
  echo "{}"
  exit 0
fi
exit 0
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let bin = compiled_fixture::wrap_script(tmp.path(), "fake-oc-nomini", &script, &[]);
    let cmd = bin.display().to_string();

    // 1. Doctor reports interactive ok + prompted resume unavailable.
    let doctor_compat = crate::agent::registration(AgentKind::OpenCode)
        .check_compatibility_decision(
            &cmd,
            Some(&ws),
            Some(&home),
            crate::agent::LaunchMode::Interactive,
        )
        .expect("OpenCode decision")
        .expect("interactive compatibility succeeds");
    assert!(
        doctor_compat.detail().contains("interactive ok")
            && doctor_compat.detail().contains("prompted resume unavailable"),
        "expected dual-mode detail, got: {}",
        doctor_compat.detail()
    );

    // 2. Controller mode-aware availability succeeds for Interactive, fails for PromptedResume.
    let transport = RecordingTransport::default();
    let controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::OpenCode,
        cmd,
        actor.clone(),
        Box::new(transport),
    );
    let budget = crate::agent::command_probe::Budget::default_now();
    let cancel = crate::agent::command_probe::CancelToken::new();
    controller
        .ensure_available_for_mode_with(crate::agent::LaunchMode::Interactive, budget, &cancel)
        .expect("interactive mode succeeds");
    assert!(
        controller
            .ensure_available_for_mode_with(
                crate::agent::LaunchMode::PromptedResume,
                budget,
                &cancel
            )
            .is_err(),
        "prompted resume without --mini must fail availability"
    );

    // 3. Prompted resume prepare_launch fails BEFORE creating any private LaunchBundle.
    let resume_req = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor.clone(),
        SessionPlan::resume(AgentSession::new("oc-res-1").unwrap()),
        Some("follow up prompt".to_owned()),
        AccessMode::Unrestricted,
    );
    assert!(
        controller.prepare_launch(&resume_req).is_err(),
        "prompted resume prepare_launch must fail"
    );
    let launches_dir = ws.paths().launches_dir();
    assert!(
        !launches_dir.exists()
            || fs::read_dir(&launches_dir)
                .unwrap()
                .find_map(Result::ok)
                .is_none(),
        "prompted resume failure must happen before creating any LaunchBundle"
    );

    // 4. Fresh prompted launch succeeds even without `--mini`.
    let fresh_req = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("oc-fresh-1").unwrap()),
        Some("fresh prompt".to_owned()),
        AccessMode::Unrestricted,
    );
    controller
        .prepare_launch(&fresh_req)
        .expect("fresh prompted OpenCode launch succeeds without --mini");
}

struct SwapDuringSpawnTransport {
    link: std::path::PathBuf,
    replacement: std::path::PathBuf,
    shutdown_called: Arc<std::sync::atomic::AtomicBool>,
    fail_shutdown: Arc<std::sync::atomic::AtomicBool>,
}

impl AgentTransport for SwapDuringSpawnTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        let tmp_link = self.link.with_extension("swap-tmp");
        symlink(&self.replacement, &tmp_link).unwrap();
        fs::rename(&tmp_link, &self.link).unwrap();
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        !self
            .shutdown_called
            .load(std::sync::atomic::Ordering::SeqCst)
            || self.fail_shutdown.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.shutdown_called
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if self.fail_shutdown.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(AgentError::Transport("forced shutdown failure".to_owned()));
        }
        Ok(())
    }
}

#[test]
fn post_spawn_recheck_mismatch_shuts_down_child_and_cleans_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let good = compiled_fixture::fake_codex_bin();
    let bad = write_fake_codex_0179(tmp.path(), "codex-bad-post");
    let link = tmp.path().join("codex-post-swap");
    symlink(good, &link).unwrap();

    let shutdown_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        link.display().to_string(),
        actor.clone(),
        Box::new(SwapDuringSpawnTransport {
            link,
            replacement: bad,
            shutdown_called: Arc::clone(&shutdown_called),
            fail_shutdown: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-post-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    let prepared = controller.prepare_launch(&request).expect("prepare ok");
    let err = controller
        .spawn_prepared(prepared)
        .expect_err("post-spawn mismatch must fail closed");
    assert!(
        err.to_string().contains("changed before spawn"),
        "unexpected error: {err}"
    );
    assert!(
        shutdown_called.load(std::sync::atomic::Ordering::SeqCst),
        "post-spawn mismatch must shut down the spawned child"
    );
}

#[test]
fn post_spawn_failed_shutdown_retains_bundle_lock_and_blocks_duplicate_spawn() {
    use fs2::FileExt as _;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("workspace");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(&root, &home);
    let actor = test_actor();

    let good = compiled_fixture::fake_codex_bin();
    let bad = write_fake_codex_0179(tmp.path(), "codex-bad-post-lock");
    let link = tmp.path().join("codex-post-lock-swap");
    symlink(good, &link).unwrap();

    let shutdown_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fail_shutdown = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        link.display().to_string(),
        actor.clone(),
        Box::new(SwapDuringSpawnTransport {
            link: link.clone(),
            replacement: bad,
            shutdown_called: Arc::clone(&shutdown_called),
            fail_shutdown: Arc::clone(&fail_shutdown),
        }),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor.clone(),
        SessionPlan::fresh(AgentSession::new("codex-post-lock-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    let prepared = controller.prepare_launch(&request).expect("prepare ok");
    let err = controller
        .spawn_prepared(prepared)
        .expect_err("post-spawn mismatch with failed shutdown must fail closed");
    assert!(
        err.to_string().contains("child shutdown failed"),
        "error must distinguish uncertain spawned child from pre-spawn failure, got: {err}"
    );

    // Kernel owner lock MUST still be held by AgentController (try_lock_exclusive fails).
    let launches_dir = ws.paths().launches_dir();
    let bundle_dir = fs::read_dir(&launches_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .next()
        .expect("live bundle directory must remain on disk");
    let lock_file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(bundle_dir.join("owner.lock"))
        .expect("open owner.lock");
    assert!(
        lock_file.try_lock_exclusive().is_err(),
        "AgentController must still hold the exclusive kernel lock on owner.lock"
    );
    drop(lock_file);

    // Restore symlink to good and verify duplicate spawn is refused while active bundle is retained.
    let tmp_link = tmp.path().join("codex-post-lock-restore");
    symlink(good, &tmp_link).unwrap();
    fs::rename(&tmp_link, &link).unwrap();
    let request2 = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-post-lock-2").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    let prepared2 = controller.prepare_launch(&request2).expect("prepare2 ok");
    let dup_err = controller
        .spawn_prepared(prepared2)
        .expect_err("duplicate spawn must be refused while unstopped child bundle is held");
    assert!(
        dup_err.to_string().contains("cleanup is still pending"),
        "expected pending-cleanup error, got: {dup_err}"
    );

    // Once shutdown succeeds, bundle and lock are cleaned up.
    fail_shutdown.store(false, std::sync::atomic::Ordering::SeqCst);
    controller.shutdown().expect("shutdown succeeds");
    assert!(
        !bundle_dir.exists(),
        "bundle directory must be cleaned up after confirmed shutdown"
    );
}

#[test]
fn pinned_command_preserves_pinned_assignments() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(tmp.path(), &home);
    let bin = compiled_fixture::fake_codex_bin();
    let raw = format!("NO_COLOR=1 {}", bin.display());
    let frontend = crate::agent::codex::CodexFrontend::new(raw);
    let (_, checked) = crate::agent::controller::compatibility::decide_for_frontend(
        &ws,
        &frontend,
        crate::agent::registry::LaunchMode::Interactive,
        crate::agent::command_probe::Budget::default_now(),
        &crate::agent::command_probe::CancelToken::new(),
    )
    .expect("compatibility ok")
    .expect("checked command present");
    let rendered = checked.pinned_command();
    assert!(
        rendered.contains("NO_COLOR='1'") || rendered.contains("NO_COLOR=\"1\""),
        "pinned_command must preserve pinned_assignments, got: {rendered}"
    );
}

#[test]
fn codex_wrapper_vs_vendor_version_mismatch_fails_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(tmp.path(), &home);

    let pkg_root = tmp.path().join("node_modules/@openai/codex");
    let bin_dir = pkg_root.join("bin");
    let triple = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-unknown-linux-musl"
    } else {
        "x86_64-unknown-linux-musl"
    };
    let vendor_bin_dir = pkg_root.join("vendor").join(triple).join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::create_dir_all(&vendor_bin_dir).unwrap();
    fs::write(
        pkg_root.join("package.json"),
        r#"{"name":"@openai/codex","version":"0.178.0","bin":{"codex":"bin/codex.js"}}"#,
    )
    .unwrap();
    // JS wrapper reports supported 0.178.0 via a compiled native `node` fixture,
    // while native vendor binary reports unsupported 0.179.0.
    let wrapper_ver = tmp.path().join("wrapper-0178.version");
    fs::write(&wrapper_ver, "codex-cli 0.178.0\n").unwrap();
    let fake_node = compiled_fixture::install_fixture(
        tmp.path(),
        "node",
        &format!("VERSION_FILE={}\nDEFAULT_EXIT=0\n", wrapper_ver.display()),
    );
    let js_wrapper = bin_dir.join("codex.js");
    fs::write(
        &js_wrapper,
        format!(
            "#!{}\n// fake @openai/codex wrapper reporting 0.178.0\n",
            fake_node.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&js_wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    // Warm macOS per-inode first-exec script evaluation outside the 2 s probe cap.
    let warm = std::process::Command::new(&js_wrapper)
        .arg("--version")
        .output()
        .expect("warm js wrapper");
    assert!(warm.status.success(), "js wrapper warmup failed");

    let vendor_ver = tmp.path().join("vendor-0179.version");
    fs::write(&vendor_ver, "codex-cli 0.179.0\n").unwrap();
    let _vendor_bin = compiled_fixture::install_fixture(
        &vendor_bin_dir,
        "codex",
        &format!("VERSION_FILE={}\nDEFAULT_EXIT=0\n", vendor_ver.display()),
    );

    let frontend = crate::agent::codex::CodexFrontend::new(js_wrapper.display().to_string());
    let err = crate::agent::controller::compatibility::decide_for_frontend(
        &ws,
        &frontend,
        crate::agent::registry::LaunchMode::Interactive,
        crate::agent::command_probe::Budget::default_now(),
        &crate::agent::command_probe::CancelToken::new(),
    )
    .expect_err("wrapper-vs-native vendor version disagreement must fail closed");
    assert!(
        err.to_string().contains("0.179.0") && err.to_string().contains("0.178.0"),
        "expected native vendor 0.179.0 rejection despite 0.178.0 wrapper, got: {err}"
    );
}

#[test]
fn n8_changed_selector_before_instructions_or_opencode_discovery_fails_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(tmp.path(), &home);

    // 1. Codex selector swapped after CheckedCommand capture fails closed before instructions run.
    let good = compiled_fixture::fake_codex_bin();
    let bad = write_fake_codex_0179(tmp.path(), "n8-codex-bad");
    let link = tmp.path().join("n8-codex-link");
    symlink(good, &link).unwrap();
    let frontend = crate::agent::codex::CodexFrontend::new(link.display().to_string());
    let budget = crate::agent::command_probe::Budget::default_now();
    let cancel = crate::agent::command_probe::CancelToken::new();
    let (_, checked) = crate::agent::controller::compatibility::decide_for_frontend(
        &ws,
        &frontend,
        crate::agent::registry::LaunchMode::Interactive,
        budget,
        &cancel,
    )
    .expect("initial compatibility ok")
    .expect("checked command");

    let tmp_link = tmp.path().join("n8-codex-swap");
    symlink(&bad, &tmp_link).unwrap();
    fs::rename(&tmp_link, &link).unwrap();
    let err = checked
        .recheck_fast(budget.effective_end(), &cancel)
        .expect_err("swapped selector must fail recheck_fast before instructions run");
    assert!(
        err.to_string().contains("changed before spawn"),
        "expected changed-before-spawn error, got: {err}"
    );

    // 2. OpenCode pinned discovery executes the verified pinned binary rather than a swapped symlink.
    let sentinel = tmp.path().join("swapped-opencode-ran.txt");
    let bad_oc_script = tmp.path().join("n8-bad-oc.sh");
    fs::write(
        &bad_oc_script,
        format!(
            "#!/bin/sh\necho swapped >> '{}'\nexit 0\n",
            sentinel.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&bad_oc_script, fs::Permissions::from_mode(0o755)).unwrap();
    let bad_oc = compiled_fixture::wrap_script(tmp.path(), "n8-bad-oc", &bad_oc_script, &[]);
    let good_oc = compiled_fixture::fake_opencode_bin();
    let oc_link = tmp.path().join("n8-oc-link");
    symlink(good_oc, &oc_link).unwrap();
    let oc_frontend = crate::agent::opencode::OpenCodeFrontend::for_workspace(
        oc_link.display().to_string(),
        ws.root().to_path_buf(),
    );
    let (_, oc_checked) = crate::agent::controller::compatibility::decide_for_frontend(
        &ws,
        &oc_frontend,
        crate::agent::registry::LaunchMode::Interactive,
        budget,
        &cancel,
    )
    .expect("opencode compatibility ok")
    .expect("opencode checked command");

    // Swap symlink to bad_oc after verification: recheck_fast fails closed, AND
    // pinned_command still points at canonical good_oc (never invoking bad_oc).
    let oc_tmp_link = tmp.path().join("n8-oc-swap");
    symlink(&bad_oc, &oc_tmp_link).unwrap();
    fs::rename(&oc_tmp_link, &oc_link).unwrap();
    assert!(
        oc_checked.recheck_fast(budget.effective_end(), &cancel).is_err(),
        "swapped OpenCode symlink must fail recheck_fast"
    );
    let pinned = oc_checked.pinned_command();
    let _ = crate::agent::AgentFrontend::resume_candidate_exists_pinned_with(
        &oc_frontend,
        &AgentSession::new("missing-session").unwrap(),
        Some(&pinned),
        budget,
        &cancel,
    );
    assert!(
        !sentinel.exists(),
        "pinned OpenCode discovery must never execute the swapped symlink target"
    );
}

#[test]
fn post_spawn_failed_shutdown_and_mark_spawned_failure_retains_bundle_lock() {
    use fs2::FileExt as _;

    struct SwapAndFreezeBundleTransport {
        link: std::path::PathBuf,
        replacement: std::path::PathBuf,
        launches_dir: std::path::PathBuf,
        frozen_dir: Arc<Mutex<Option<std::path::PathBuf>>>,
        fail_shutdown: Arc<std::sync::atomic::AtomicBool>,
    }

    impl AgentTransport for SwapAndFreezeBundleTransport {
        fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
            let tmp_link = self.link.with_extension("swap");
            let _ = fs::remove_file(&tmp_link);
            symlink(&self.replacement, &tmp_link).unwrap();
            fs::rename(&tmp_link, &self.link).unwrap();
            if let Some(dir) = fs::read_dir(&self.launches_dir)
                .ok()
                .and_then(|mut it| it.find_map(Result::ok))
                .map(|e| e.path())
            {
                // Make bundle directory read-only so bundle.mark_spawned() fails.
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
                *self.frozen_dir.lock().unwrap() = Some(dir);
            }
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
            Some(999_998)
        }
        fn shutdown(&mut self) -> Result<(), AgentError> {
            if self.fail_shutdown.load(std::sync::atomic::Ordering::SeqCst) {
                Err(AgentError::Frontend("forced shutdown failure".to_owned()))
            } else {
                Ok(())
            }
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let ws = make_workspace(tmp.path(), &home);
    let actor = test_actor();
    let good = compiled_fixture::fake_codex_bin();
    let bad = write_fake_codex_0179(tmp.path(), "codex-mark-fail-bad");
    let link = tmp.path().join("codex-mark-fail-link");
    symlink(good, &link).unwrap();

    let frozen_dir = Arc::new(Mutex::new(None));
    let fail_shutdown = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&ws),
        AgentKind::Codex,
        link.display().to_string(),
        actor.clone(),
        Box::new(SwapAndFreezeBundleTransport {
            link: link.clone(),
            replacement: bad,
            launches_dir: ws.paths().launches_dir(),
            frozen_dir: Arc::clone(&frozen_dir),
            fail_shutdown: Arc::clone(&fail_shutdown),
        }),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor.clone(),
        SessionPlan::fresh(AgentSession::new("codex-mark-fail-1").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    let prepared = controller.prepare_launch(&request).expect("prepare ok");
    let err = controller
        .spawn_prepared(prepared)
        .expect_err("post-spawn mismatch with failed shutdown + mark_spawned must fail closed");
    assert!(err.to_string().contains("child shutdown failed"), "{err}");

    let bundle_dir = frozen_dir.lock().unwrap().clone().expect("bundle dir recorded");
    let lock_file = fs::OpenOptions::new()
        .read(true)
        .open(bundle_dir.join("owner.lock"))
        .expect("open owner.lock");
    assert!(
        lock_file.try_lock_exclusive().is_err(),
        "exclusive owner.lock must stay held even when mark_spawned failed"
    );
    drop(lock_file);

    // Restore symlink and verify duplicate spawn is STILL blocked.
    let tmp_link = tmp.path().join("codex-mark-fail-restore");
    symlink(good, &tmp_link).unwrap();
    fs::rename(&tmp_link, &link).unwrap();
    let request2 = LaunchRequest::from_trusted_context(
        Arc::clone(&ws),
        actor,
        SessionPlan::fresh(AgentSession::new("codex-mark-fail-2").unwrap()),
        None,
        AccessMode::Unrestricted,
    );
    let prepared2 = controller.prepare_launch(&request2).expect("prepare2 ok");
    let dup_err = controller
        .spawn_prepared(prepared2)
        .expect_err("duplicate spawn must remain blocked");
    assert!(
        dup_err.to_string().contains("cleanup is still pending"),
        "{dup_err}"
    );

    // Restore directory permissions + allow shutdown, then verify cleanup succeeds.
    fs::set_permissions(&bundle_dir, fs::Permissions::from_mode(0o700)).unwrap();
    fail_shutdown.store(false, std::sync::atomic::Ordering::SeqCst);
    controller.shutdown().expect("shutdown succeeds");
    assert!(!bundle_dir.exists(), "bundle must be cleaned after shutdown");
}
