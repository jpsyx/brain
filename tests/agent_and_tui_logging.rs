//! Diagnostics: controller, probe, PTY, skill-signal, and sidecar
//! logging must be recorded without leaking configured commands, env
//! values, or signal contents.

use std::path::Path;
use std::sync::Arc;

use brain::access::AccessMode;
use brain::actor::{ActorContext, RequestIdentity, resolve_actor};
use brain::agent::{
    AgentController, AgentError, AgentKind, AgentSession, AgentTransport, InputSequence,
    LaunchRequest, LaunchSpec, SessionPlan,
};
use brain::logging::index::{
    ActiveSessionPointer, read_live_active_pointer, remove_active_pointer,
    workspace_active_logs_path, write_active_pointer,
};
use brain::logging::writer::Logger;
use brain::logging::{
    LogInitConfig, ProcessRole, SessionLogFile, init_with, path as current_log_path,
};
use brain::pty_pane::PtyPane;
use brain::skill_session::signal;
use brain::users::{USERS_SCHEMA_VERSION, User, UserId, Users};
use brain::workspace::{WorkspaceContext, WorkspaceId, WorkspaceName};

const CANARY: &str = "canary-secret-value-9f3a";

fn workspace(home: &Path) -> Arc<WorkspaceContext> {
    let root = home.join("family");
    std::fs::create_dir_all(root.join(".config")).expect("workspace config");
    std::fs::write(root.join("AGENTS.md"), "Test workspace guidance.").expect("agents file");
    let id = WorkspaceId::parse("e806258e-491a-436d-9db4-a5ca9903e0d4").expect("id");
    brain::workspace::WorkspaceManifest::new(id)
        .write_new(&root)
        .expect("manifest");
    Arc::new(
        WorkspaceContext::new(
            home,
            id,
            WorkspaceName::parse("family").expect("name"),
            &root,
            "tester",
            home,
        )
        .expect("workspace"),
    )
}

fn actor() -> ActorContext {
    let id = UserId::parse("tester").expect("user id");
    resolve_actor(
        &id,
        RequestIdentity::Local,
        &Users {
            schema_version: USERS_SCHEMA_VERSION,
            users: vec![User {
                id: id.clone(),
                name: "Tester".to_owned(),
                phones: Vec::new(),
                emails: Vec::new(),
                response_email: None,
            }],
        },
    )
    .expect("actor context")
}

struct RecordingTransport {
    fail_spawn: bool,
    alive: bool,
}

impl AgentTransport for RecordingTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        if self.fail_spawn {
            return Err(AgentError::Transport("injected spawn failure".to_owned()));
        }
        self.alive = true;
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        self.alive
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.alive = false;
        Ok(())
    }
}

#[path = "support/compiled_fixture_core.rs"]
mod compiled_fixture;

/// A fake Claude that passes the version probe. Its file name carries the
/// canary so any log line echoing the configured command fails the test.
fn fake_claude_command(dir: &Path) -> String {
    let ver = dir.join("ver.txt");
    let help = dir.join("help.txt");
    let auth = dir.join("auth.json");
    std::fs::write(&ver, "2.1.345 (Claude Code)\n").expect("write ver");
    std::fs::write(&help, "--system-prompt-snapshot off\n").expect("write help");
    std::fs::write(&auth, "{\"loggedIn\":true,\"authMethod\":\"api_key\"}\n").expect("write auth");
    let bin = compiled_fixture::install_fixture(
        dir,
        &format!("{CANARY}-claude"),
        &format!(
            "VERSION_FILE={}\nHELP_FILE={}\nAUTH_STATUS_FILE={}\n",
            ver.display(),
            help.display(),
            auth.display(),
        ),
    );
    format!("'{}'", bin.display())
}

fn read_log() -> String {
    let path = current_log_path().expect("global log path");
    std::fs::read_to_string(path).expect("read run log")
}

#[test]
fn signal_controller_and_pty_diagnostics_are_logged_without_secrets() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::write(
        home.join(".claude.json"),
        r#"{"hasCompletedOnboarding":true,"projects":{}}"#,
    )
    .expect("seed claude profile");
    let logs_dir = temp.path().join("logs");
    let _guard = init_with(LogInitConfig {
        role: ProcessRole::Tui,
        workspace: Some("family".to_owned()),
        verbose: false,
        stdout: false,
        logs_dir: Some(logs_dir),
        max_file_bytes: None,
    })
    .expect("init logging");

    let selected = workspace(&home);

    // --- skill-session signal: malformed file is logged, missing is silent.
    let signal_path = signal::done_path(&selected, "tok-malformed").expect("signal path");
    std::fs::create_dir_all(signal_path.parent().expect("parent")).expect("signal dir");
    std::fs::write(&signal_path, format!("not json {CANARY}")).expect("malformed signal");
    assert!(signal::read_signal(&selected, "tok-malformed").is_none());
    let log_after_malformed = read_log();
    assert!(
        log_after_malformed.contains("skill session signal"),
        "malformed signal must be logged:\n{log_after_malformed}"
    );
    assert!(
        !log_after_malformed.contains(CANARY),
        "signal contents must never reach the log:\n{log_after_malformed}"
    );
    let malformed_lines = log_after_malformed.matches("skill session signal").count();
    assert!(signal::read_signal(&selected, "tok-absent").is_none());
    assert_eq!(
        read_log().matches("skill session signal").count(),
        malformed_lines,
        "a missing signal file is the normal poll outcome and must not log"
    );

    // --- controller: launch, new session, resume check, shutdown.
    let command = fake_claude_command(&home);
    let mut controller = AgentController::for_workspace_with_command(
        Arc::clone(&selected),
        AgentKind::Claude,
        command,
        actor(),
        Box::new(RecordingTransport {
            fail_spawn: false,
            alive: false,
        }),
    );
    controller
        .ensure_available()
        .expect("fake claude available");
    let session = AgentSession::new(uuid::Uuid::new_v4().to_string()).expect("session");
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&selected),
        actor(),
        SessionPlan::fresh(session.clone()),
        None,
        AccessMode::Unrestricted,
    );
    controller.launch(&request).expect("launch");
    controller.start_new_session().expect("start new session");
    let _ = controller
        .resume_candidate_exists(&session)
        .expect("resume check");
    controller.shutdown().expect("shutdown");
    let log_after_controller = read_log();
    for needle in [
        "agent launch",
        "plan=fresh",
        "agent start_new_session",
        "agent resume_candidate_exists",
        "agent shutdown",
    ] {
        assert!(
            log_after_controller.contains(needle),
            "missing {needle:?} in log:\n{log_after_controller}"
        );
    }
    assert!(
        !log_after_controller.contains(CANARY),
        "configured command must never reach the log:\n{log_after_controller}"
    );

    // --- controller: spawn failure logs the outcome and rollback.
    std::fs::create_dir_all(home.join("second")).expect("second dir");
    let command = fake_claude_command(&home.join("second"));
    let mut failing = AgentController::for_workspace_with_command(
        Arc::clone(&selected),
        AgentKind::Claude,
        command,
        actor(),
        Box::new(RecordingTransport {
            fail_spawn: true,
            alive: false,
        }),
    );
    let request = LaunchRequest::from_trusted_context(
        Arc::clone(&selected),
        actor(),
        SessionPlan::fresh(AgentSession::new(uuid::Uuid::new_v4().to_string()).expect("session")),
        None,
        AccessMode::Unrestricted,
    );
    assert!(failing.launch(&request).is_err());
    let log_after_failure = read_log();
    assert!(
        log_after_failure.contains("agent launch failed"),
        "launch failure must be logged:\n{log_after_failure}"
    );
    assert!(
        !log_after_failure.contains(CANARY),
        "configured command must never reach the log:\n{log_after_failure}"
    );

    // --- PTY: spawn logs size and env key count, never env values.
    let cwd = selected.root().to_path_buf();
    let env = vec![("BRAIN_TEST_SECRET".to_owned(), CANARY.to_owned())];
    let mut pane =
        PtyPane::spawn_shell_command_with_env("exit 3", &env, &cwd, 24, 80).expect("pty spawn");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while AgentTransport::is_alive(&pane) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!AgentTransport::is_alive(&pane), "pty child should exit");
    let _ = pane.shutdown();
    // Give the waiter thread a moment to record its log line.
    std::thread::sleep(std::time::Duration::from_millis(100));
    let log_after_pty = read_log();
    assert!(
        log_after_pty.contains("pty spawn"),
        "pty spawn must be logged:\n{log_after_pty}"
    );
    assert!(
        log_after_pty.contains("pty child exited"),
        "pty child exit must be logged:\n{log_after_pty}"
    );
    assert!(
        !log_after_pty.contains(CANARY),
        "env values must never reach the log:\n{log_after_pty}"
    );
}

#[test]
fn sidecar_pointer_round_trips_owned_and_related_session_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::write(
        home.join(".claude.json"),
        r#"{"hasCompletedOnboarding":true,"projects":{}}"#,
    )
    .expect("seed claude profile");
    let selected = workspace(&home);
    let logs_dir = temp.path().join("logs");
    let mut logger = Logger::create_at(
        &logs_dir,
        ProcessRole::Tui,
        Some("family"),
        0,
        chrono::Local::now(),
        std::process::id(),
    )
    .expect("logger");
    let related_path = logs_dir.join("2026-12-06T10-00-00__server__global__p4242.log");
    logger.register_related_file(SessionLogFile {
        path: related_path.clone(),
        role: ProcessRole::Server,
        workspace: "global".to_owned(),
        started_at: chrono::Local::now(),
        ended_at: None,
        is_current: false,
    });
    let files = logger.session_files();
    assert_eq!(files.len(), 2);
    let current = files
        .iter()
        .find(|file| file.is_current)
        .expect("current segment")
        .path
        .clone();
    let pointer = ActiveSessionPointer {
        pid: std::process::id(),
        generation: None,
        started_at: chrono::Local::now(),
        current_path: current,
        files,
    };
    let sidecar = workspace_active_logs_path(selected.paths());
    write_active_pointer(&sidecar, &pointer).expect("write sidecar");
    let read = read_live_active_pointer(&sidecar).expect("live sidecar");
    assert_eq!(read.files.len(), 2);
    assert!(read.files.iter().any(|file| file.path == related_path));
    remove_active_pointer(&sidecar);
    assert!(read_live_active_pointer(&sidecar).is_none());
}
