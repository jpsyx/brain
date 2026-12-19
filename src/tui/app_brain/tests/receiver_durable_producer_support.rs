use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use super::*;

const RECEIVER_TURN_ID: &str = "matrix-receiver-turn";

#[derive(Clone, Copy)]
pub(super) enum ProducerStage {
    ReorderedProgress,
    Accepted,
    Progressing,
    Completed,
}

pub(super) fn produce_stage(
    app: &App,
    kind: AgentKind,
    session: &AgentSession,
    path: &Path,
    stage: ProducerStage,
) {
    if kind == AgentKind::OpenCode
        && matches!(stage, ProducerStage::ReorderedProgress | ProducerStage::Accepted)
    {
        run_opencode_stage(app, session, path, stage);
        return;
    }
    match stage {
        ProducerStage::ReorderedProgress => {
            run_bridge(
                app,
                kind,
                path,
                &progress_payload(kind, session, "turn-before"),
            );
        }
        ProducerStage::Accepted => {
            run_bridge(app, kind, path, &acceptance_payload(app, kind, session));
        }
        ProducerStage::Progressing => {
            run_bridge(
                app,
                kind,
                path,
                &progress_payload(kind, session, "turn-current"),
            );
        }
        ProducerStage::Completed => run_stop_hook(app, kind, session, path),
    }
}

pub(super) fn produce_completion(app: &App, kind: AgentKind, session: &AgentSession, path: &Path) {
    produce_stage(app, kind, session, path, ProducerStage::Completed);
}

fn run_opencode_stage(app: &App, session: &AgentSession, path: &Path, stage: ProducerStage) {
    let stage = match stage {
        ProducerStage::ReorderedProgress => "reordered_progress",
        ProducerStage::Accepted => "accepted",
        ProducerStage::Progressing => "progressing",
        ProducerStage::Completed => "completed",
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let active = app.receiver.active_durable_run().expect("active receiver");
    let scope = active.attribution.scope();
    let mut cmd = Command::new(javascript_runtime());
    cmd.arg(root.join("tests/fixtures/opencode/plugin_harness.js"))
        .arg(root.join("scripts/opencode_brain_plugin.js"))
        .arg("external_observation_stage")
        .env("BRAIN_WORKSPACE_ID", scope.workspace_id().to_string())
        .env("BRAIN_WORKSPACE", app.context.workspace().name().as_str())
        .env("BRAIN_ROOT", app.context.workspace().root())
        .env("BRAIN_ACTOR_ID", scope.actor().user_id().as_str())
        .env("BRAIN_CHANNEL", scope.actor().channel().as_str())
        .env("BRAIN_AGENT_KIND", "opencode")
        .env("BRAIN_INSTANCE_ID", active.attribution.instance())
        .env("BRAIN_PID", std::process::id().to_string())
        .env("BRAIN_STATE_DB", app.context.state_db_path())
        .env(
            "BRAIN_RESPONSE_DIR",
            app.context.workspace().paths().responses_dir(),
        )
        .env("BRAIN_RESPONSE_ID", active.attribution.instance())
        .env(
            "BRAIN_RECEIVER_JOB_TOKEN",
            active.claim.job().token().to_string(),
        )
        .env("BRAIN_RECEIVER_OBSERVATION_PATH", path)
        .env("TEST_RECEIVER_SESSION_ID", session.as_str())
        .env("TEST_RECEIVER_STAGE", stage);
    let ws_id = scope.workspace_id().to_string();
    #[cfg(unix)]
    let _grant = attach_receiver_producer_grant(
        &mut cmd,
        &ws_id,
        scope.actor().user_id().as_str(),
        scope.actor().channel().as_str(),
        "opencode",
        active.attribution.instance(),
        active.attribution.instance(),
    );
    let output = cmd.output().expect("run OpenCode producer harness");
    assert_process_succeeded(&output);
}

pub(super) fn run_stop_hook(app: &App, kind: AgentKind, session: &AgentSession, path: &Path) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let active = app.receiver.active_durable_run().expect("active receiver");
    let scope = active.attribution.scope();
    let payload = if kind == AgentKind::Codex {
        serde_json::json!({
            "thread_id": session.as_str(),
            "last_assistant_message": "matrix completion",
            "turn_id": "matrix-turn-final",
        })
    } else {
        serde_json::json!({
            "session_id": session.as_str(),
            "last_assistant_message": "matrix completion",
            "turn_id": "matrix-turn-final",
        })
    };
    let mut cmd = Command::new("python3");
    cmd.arg(root.join("scripts/agent_session_stop_hook.py"))
        .env("BRAIN_WORKSPACE_ID", scope.workspace_id().to_string())
        .env("BRAIN_ROOT", app.context.workspace().root())
        .env("BRAIN_ACTOR_ID", scope.actor().user_id().as_str())
        .env("BRAIN_CHANNEL", scope.actor().channel().as_str())
        .env("BRAIN_AGENT_KIND", kind.as_str())
        .env("BRAIN_INSTANCE_ID", active.attribution.instance())
        .env("BRAIN_PID", std::process::id().to_string())
        .env("BRAIN_STATE_DB", app.context.state_db_path())
        .env(
            "BRAIN_RESPONSE_DIR",
            app.context.workspace().paths().responses_dir(),
        )
        .env("BRAIN_RESPONSE_ID", active.attribution.instance())
        .env(
            "BRAIN_RECEIVER_JOB_TOKEN",
            active.claim.job().token().to_string(),
        )
        .env("BRAIN_RECEIVER_OBSERVATION_PATH", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let ws_id = scope.workspace_id().to_string();
    #[cfg(unix)]
    let _grant = attach_receiver_producer_grant(
        &mut cmd,
        &ws_id,
        scope.actor().user_id().as_str(),
        scope.actor().channel().as_str(),
        kind.as_str(),
        active.attribution.instance(),
        active.attribution.instance(),
    );
    let mut child = cmd.spawn().expect("spawn stop hook");
    child
        .stdin
        .take()
        .expect("stop hook stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write stop payload");
    let output = child.wait_with_output().expect("wait for stop hook");
    assert_process_succeeded(&output);
}

#[cfg(unix)]
fn attach_receiver_producer_grant(
    cmd: &mut Command,
    workspace_id: &str,
    actor_id: &str,
    channel: &str,
    frontend: &str,
    instance_id: &str,
    response_id: &str,
) -> (tempfile::TempDir, std::fs::File) {
    use fs2::FileExt as _;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let dir = tempfile::TempDir::new().expect("grant tempdir");
    let bundle = dir.path().join("bundle");
    let lifecycle = bundle.join("lifecycle");
    std::fs::create_dir_all(&lifecycle).unwrap();
    std::fs::set_permissions(&bundle, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&lifecycle, std::fs::Permissions::from_mode(0o700)).unwrap();
    let lock_path = bundle.join("owner.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    lock.lock_exclusive().unwrap();
    let meta = std::fs::metadata(&lock_path).unwrap();
    let lock_id = format!("{}:{}", meta.dev(), meta.ino());
    let nonce = "test-receiver-producer-nonce";
    let grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": nonce,
        "generation": 1,
        "role": "receiver",
        "owner_lock_id": lock_id,
        "workspace_id": workspace_id,
        "actor_id": actor_id,
        "channel": channel,
        "frontend": frontend,
        "instance_id": instance_id,
        "pid": std::process::id(),
        "response_id": response_id,
    });
    let grant_path = lifecycle.join("grant.json");
    std::fs::write(&grant_path, serde_json::to_vec(&grant).unwrap()).unwrap();
    std::fs::set_permissions(&grant_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let scripts_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
    for name in [
        "agent_session_start_hook.py",
        "agent_session_stop_hook.py",
        "receiver_observation_bridge.py",
    ] {
        std::fs::copy(scripts_dir.join(name), lifecycle.join(name)).unwrap();
    }
    cmd.env("BRAIN_LIFECYCLE_DIR", &lifecycle)
        .env("BRAIN_LAUNCH_NONCE", nonce);
    (dir, lock)
}

fn run_bridge(app: &App, kind: AgentKind, path: &Path, payload: &serde_json::Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let active = app.receiver.active_durable_run().expect("active receiver");
    let scope = active.attribution.scope();
    let mut cmd = Command::new("python3");
    cmd.arg(root.join("scripts/receiver_observation_bridge.py"))
        .env("BRAIN_STATE_DB", app.context.state_db_path())
        .env("BRAIN_WORKSPACE_ID", scope.workspace_id().to_string())
        .env("BRAIN_ACTOR_ID", scope.actor().user_id().as_str())
        .env("BRAIN_CHANNEL", scope.actor().channel().as_str())
        .env("BRAIN_AGENT_KIND", kind.as_str())
        .env("BRAIN_INSTANCE_ID", active.attribution.instance())
        .env("BRAIN_PID", std::process::id().to_string())
        .env("BRAIN_RESPONSE_ID", active.attribution.instance())
        .env("BRAIN_RECEIVER_JOB_TOKEN", active_job_token(app))
        .env("BRAIN_RECEIVER_OBSERVATION_PATH", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let ws_id = scope.workspace_id().to_string();
    #[cfg(unix)]
    let _grant = attach_receiver_producer_grant(
        &mut cmd,
        &ws_id,
        scope.actor().user_id().as_str(),
        scope.actor().channel().as_str(),
        kind.as_str(),
        active.attribution.instance(),
        active.attribution.instance(),
    );
    let mut child = cmd.spawn().expect("spawn observation bridge");
    child
        .stdin
        .take()
        .expect("observation bridge stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write observation payload");
    let output = child
        .wait_with_output()
        .expect("wait for observation bridge");
    assert_process_succeeded(&output);
}

fn acceptance_payload(app: &App, kind: AgentKind, session: &AgentSession) -> serde_json::Value {
    let marker = format!(
        "matrix\n<!-- brain:receiver-job-token={} -->",
        active_job_token(app)
    );
    let mut payload = serde_json::json!({
        "hook_event_name": "UserPromptSubmit",
        "prompt": marker,
    });
    payload[session_field(kind)] = serde_json::json!(session.as_str());
    let turn_id = if kind == AgentKind::OpenCode {
        "matrix-user"
    } else {
        RECEIVER_TURN_ID
    };
    payload[accepted_turn_field(kind)] = serde_json::json!(turn_id);
    payload
}

/// Codex names its conversation `thread_id`; every other frontend reports a
/// `session_id`.
const fn session_field(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Codex => "thread_id",
        AgentKind::Claude | AgentKind::OpenCode | AgentKind::Pi => "session_id",
    }
}

/// Claude's hook payload carries the accepted turn as `prompt_id`; the other
/// frontends' bridges report `turn_id`.
const fn accepted_turn_field(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Claude => "prompt_id",
        AgentKind::Codex | AgentKind::OpenCode | AgentKind::Pi => "turn_id",
    }
}

fn progress_payload(kind: AgentKind, session: &AgentSession, turn: &str) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "hook_event_name": "PostToolUse",
        "tool_use_id": turn,
    });
    payload[session_field(kind)] = serde_json::json!(session.as_str());
    let turn_id = if kind == AgentKind::OpenCode {
        "matrix-user"
    } else {
        RECEIVER_TURN_ID
    };
    payload[accepted_turn_field(kind)] = serde_json::json!(turn_id);
    payload
}

pub(super) fn snapshot(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(path).expect("observation snapshot"))
        .expect("valid observation snapshot")
}

pub(super) fn snapshot_timestamp(snapshot: &serde_json::Value, field: &str) -> u64 {
    snapshot[field].as_u64().expect("snapshot timestamp")
}

fn assert_process_succeeded(output: &Output) {
    assert!(
        output.status.success(),
        "receiver observation producer process failed"
    );
}

fn javascript_runtime() -> &'static str {
    ["bun", "node"]
        .into_iter()
        .find(|runtime| Command::new(runtime).arg("--version").output().is_ok())
        .expect("the OpenCode producer matrix requires Bun or Node")
}

fn active_instance(app: &App) -> String {
    app.receiver
        .active_durable_run()
        .expect("active receiver")
        .attribution
        .instance()
        .to_owned()
}

fn active_job_token(app: &App) -> String {
    app.receiver
        .active_durable_run()
        .expect("active receiver")
        .claim
        .job()
        .token()
        .to_string()
}

pub(super) fn active_observation_path(app: &App) -> PathBuf {
    app.context
        .workspace()
        .paths()
        .receiver_observations_dir()
        .join(format!("{}.json", active_instance(app)))
}

pub(super) fn active_completion_path(app: &App) -> PathBuf {
    app.context
        .workspace()
        .paths()
        .responses_dir()
        .join(format!("{}.json", active_instance(app)))
}

pub(super) fn rotate_active_session(app: &App, session_id: &str) -> AgentSession {
    let session = AgentSession::new(session_id).expect("native session");
    rusqlite::Connection::open(app.context.state_db_path())
        .expect("lifecycle fixture connection")
        .execute(
            "UPDATE brain_sessions SET agent_session_id = ?1 WHERE brain_instance_id = ?2",
            rusqlite::params![session.as_str(), active_instance(app)],
        )
        .expect("simulate lifecycle native session");
    session
}
