use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

pub(super) const JOB_TOKEN: &str = "11111111-1111-4111-8111-111111111111";
pub(super) const INSTANCE_ID: &str = "22222222-2222-4222-8222-222222222222";
pub(super) const SESSION_ID: &str = "receiver-session-1";

pub(super) fn bridge_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("receiver_observation_bridge.py")
}

pub(super) fn observation_directory(temporary: &tempfile::TempDir) -> PathBuf {
    let root = std::fs::canonicalize(temporary.path()).expect("canonical temporary directory");
    let cache = root.join("workspace-cache");
    let observations = cache.join("receiver-observations");
    std::fs::create_dir_all(&observations).expect("observation directories");
    for directory in [&cache, &observations] {
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
            .expect("owner-only observation directory");
    }
    observations
}

pub(super) fn observation_path(temporary: &tempfile::TempDir, name: impl AsRef<Path>) -> PathBuf {
    observation_directory(temporary).join(name)
}

pub(super) fn run_bridge(snapshot: &Path, payload: &serde_json::Value) -> Output {
    run_bridge_with_args(snapshot, payload, &[])
}

pub(super) fn run_required_bridge(snapshot: &Path, payload: &serde_json::Value) -> Output {
    run_bridge_with_args(snapshot, payload, &["--require-write"])
}

fn run_bridge_with_args(
    snapshot: &Path,
    payload: &serde_json::Value,
    arguments: &[&str],
) -> Output {
    let mut command = Command::new("python3");
    command
        .arg(bridge_path())
        .args(arguments)
        .env("BRAIN_RECEIVER_JOB_TOKEN", JOB_TOKEN)
        .env("BRAIN_RECEIVER_OBSERVATION_PATH", snapshot)
        .env("BRAIN_INSTANCE_ID", INSTANCE_ID)
        .env("BRAIN_AGENT_KIND", "claude")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    let _grant = attach_live_receiver_grant(&mut command, "claude");
    let mut child = command.spawn().expect("spawn observation bridge");
    child
        .stdin
        .take()
        .expect("bridge stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write bridge payload");
    child.wait_with_output().expect("wait observation bridge")
}

pub(super) fn run_bridge_with_setup(
    snapshot: &Path,
    payload: &serde_json::Value,
    setup: &str,
    environment: &[(&str, &Path)],
) -> Output {
    run_bridge_with_setup_and_mode(snapshot, payload, setup, environment, false)
}

pub(super) fn run_required_bridge_with_setup(
    snapshot: &Path,
    payload: &serde_json::Value,
    setup: &str,
) -> Output {
    run_bridge_with_setup_and_mode(snapshot, payload, setup, &[], true)
}

pub(super) struct TestGrantGuard {
    _dir: tempfile::TempDir,
    _lock: std::fs::File,
}

#[cfg(unix)]
pub(super) fn attach_live_receiver_grant(command: &mut Command, kind: &str) -> TestGrantGuard {
    use fs2::FileExt as _;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let dir = tempfile::TempDir::new().expect("grant tempdir");
    let bundle = dir.path().join("bundle");
    let lifecycle = bundle.join("lifecycle");
    std::fs::create_dir_all(&lifecycle).expect("lifecycle dir");
    std::fs::set_permissions(&bundle, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&lifecycle, std::fs::Permissions::from_mode(0o700)).unwrap();
    let lock_path = bundle.join("owner.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .expect("owner lock");
    lock.lock_exclusive().expect("lock owner.lock");
    let lock_meta = std::fs::metadata(&lock_path).expect("lock meta");
    let lock_id = format!("{}:{}", lock_meta.dev(), lock_meta.ino());
    let nonce = "test-observation-bridge-nonce";
    let grant_path = lifecycle.join("grant.json");
    let mut grant = serde_json::json!({
        "schema_version": 1,
        "launch_nonce": nonce,
        "generation": 1,
        "role": "receiver",
        "owner_lock_id": lock_id,
        "workspace_id": "11111111-1111-4111-8111-111111111111",
        "actor_id": "member",
        "channel": "sms",
        "frontend": kind,
        "instance_id": INSTANCE_ID,
        "pid": 4242,
        "response_id": JOB_TOKEN,
    });
    super::owned::own_grant(&lifecycle, &mut grant);
    std::fs::write(&grant_path, serde_json::to_vec(&grant).unwrap()).unwrap();
    std::fs::set_permissions(&grant_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let state_db = dir.path().join("state.db");
    drop(brain::state::Db::open_path(&state_db).expect("open test state db"));
    command
        .env("BRAIN_STATE_DB", &state_db)
        .env("BRAIN_WORKSPACE_ID", "11111111-1111-4111-8111-111111111111")
        .env("BRAIN_ACTOR_ID", "member")
        .env("BRAIN_CHANNEL", "sms")
        .env("BRAIN_PID", "4242")
        .env("BRAIN_RESPONSE_ID", JOB_TOKEN)
        .env("BRAIN_LIFECYCLE_DIR", &lifecycle)
        .env("BRAIN_LAUNCH_NONCE", nonce);
    TestGrantGuard {
        _dir: dir,
        _lock: lock,
    }
}

fn run_bridge_with_setup_and_mode(
    snapshot: &Path,
    payload: &serde_json::Value,
    setup: &str,
    environment: &[(&str, &Path)],
    required: bool,
) -> Output {
    let required = if required { "True" } else { "False" };
    let script = format!(
        r#"
import importlib.util
import os

spec = importlib.util.spec_from_file_location("brain_receiver_bridge", os.environ["BRAIN_TEST_BRIDGE"])
bridge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bridge)
{setup}
os.umask(0o077)
try:
    succeeded = bridge.main()
except Exception:
    succeeded = False
if {required}:
    raise SystemExit(0 if succeeded else 1)
"#
    );
    let mut command = Command::new("python3");
    command
        .args(["-c", &script])
        .env("BRAIN_TEST_BRIDGE", bridge_path())
        .env("BRAIN_RECEIVER_JOB_TOKEN", JOB_TOKEN)
        .env("BRAIN_RECEIVER_OBSERVATION_PATH", snapshot)
        .env("BRAIN_INSTANCE_ID", INSTANCE_ID)
        .env("BRAIN_AGENT_KIND", "claude")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    let _grant = attach_live_receiver_grant(&mut command, "claude");
    for (name, value) in environment {
        command.env(name, value);
    }
    let mut child = command.spawn().expect("spawn configured bridge");
    child
        .stdin
        .take()
        .expect("bridge stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write bridge payload");
    child.wait_with_output().expect("wait configured bridge")
}

pub(super) fn accepted_payload(prompt: &str) -> serde_json::Value {
    serde_json::json!({
        "hook_event_name": "UserPromptSubmit",
        "session_id": SESSION_ID,
        "prompt_id": "receiver-prompt-1",
        "prompt": prompt,
    })
}

pub(super) fn run_bridge_for_kind(
    snapshot: &Path,
    kind: &str,
    payload: &serde_json::Value,
) -> Output {
    let mut command = Command::new("python3");
    command
        .arg(bridge_path())
        .env("BRAIN_RECEIVER_JOB_TOKEN", JOB_TOKEN)
        .env("BRAIN_RECEIVER_OBSERVATION_PATH", snapshot)
        .env("BRAIN_INSTANCE_ID", INSTANCE_ID)
        .env("BRAIN_AGENT_KIND", kind)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    let _grant = attach_live_receiver_grant(&mut command, kind);
    let mut child = command.spawn().expect("spawn observation bridge");
    child
        .stdin
        .take()
        .expect("bridge stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write bridge payload");
    child.wait_with_output().expect("wait observation bridge")
}

pub(super) fn snapshot(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(path).expect("observation snapshot"))
        .expect("snapshot JSON")
}

pub(super) fn progress_payload(session_id: &str, turn_id: &str) -> serde_json::Value {
    serde_json::json!({
        "hook_event_name": "PostToolUse",
        "session_id": session_id,
        "prompt_id": "receiver-prompt-1",
        "tool_use_id": turn_id,
        "turn_id": turn_id,
    })
}

pub(super) fn spawn_bridge(
    snapshot: &Path,
    payload: &serde_json::Value,
) -> (std::process::Child, Option<TestGrantGuard>) {
    let mut command = Command::new("python3");
    command
        .arg(bridge_path())
        .env("BRAIN_RECEIVER_JOB_TOKEN", JOB_TOKEN)
        .env("BRAIN_RECEIVER_OBSERVATION_PATH", snapshot)
        .env("BRAIN_INSTANCE_ID", INSTANCE_ID)
        .env("BRAIN_AGENT_KIND", "claude")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    let grant = Some(attach_live_receiver_grant(&mut command, "claude"));
    #[cfg(not(unix))]
    let grant = None;
    let mut child = command.spawn().expect("spawn concurrent bridge");
    child
        .stdin
        .take()
        .expect("concurrent bridge stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write concurrent bridge payload");
    (child, grant)
}
