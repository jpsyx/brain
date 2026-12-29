use std::path::PathBuf;
mod owned {
    use brain::ownership::schema::Record;
    include!("support/ownership_grant.rs");
}

use std::process::Command;

use brain::agent::{
    AgentObservationCursor, AgentObservationError, AgentObservationRequest, AgentSession,
};
use brain::state::{ReceiverJobToken, ReceiverObservationSet};

#[path = "receiver_observation_privacy/debug.rs"]
mod debug;
#[path = "receiver_observation_privacy/harness.rs"]
mod harness;
#[path = "receiver_observation_privacy/policy.rs"]
mod policy;

use harness::*;

const TOKEN: &str = "11111111-1111-4111-8111-111111111111";
const INSTANCE: &str = "22222222-2222-4222-8222-222222222222";
const WORKSPACE: &str = "33333333-3333-4333-8333-333333333333";
const SESSION: &str = "privacy-native-session";
const SENDER_CANARY: &str = "sender-canary-cafe@private.corp";
const LOCAL_PATH_CANARY: &str = "/Users/private-runtime-owner/receiver-secret";
const PRIVATE_HOST_CANARY: &str = "https://receiver.runtime.private.lan/callback";
const PRIVATE_CANARIES: &[&str] = &[
    "prompt-canary-7e7b",
    "body-canary-8f8c",
    "response-canary-9a9d",
    "recipient-canary-acde",
    "credential-canary-bdef",
    SENDER_CANARY,
    LOCAL_PATH_CANARY,
    PRIVATE_HOST_CANARY,
];

#[test]
fn debug_errors_and_diagnostic_contracts_redact_tokens_and_private_content() {
    let job_token = ReceiverJobToken::parse(TOKEN).expect("job token");
    let rendered_job_token = format!("{job_token:?}");
    assert_private_absent("job token Debug", &rendered_job_token, true);
    assert!(
        rendered_job_token == "ReceiverJobToken(<redacted>)",
        "job token Debug shape mismatch"
    );
    let session = AgentSession::new(PRIVATE_CANARIES[0]).expect("native session");
    let request = AgentObservationRequest::new(
        TOKEN,
        INSTANCE,
        PathBuf::from(PRIVATE_CANARIES.join("/")),
        session,
        AgentObservationCursor::launched(),
    );
    let rendered_request = format!("{request:?}");
    assert_private_absent("observation request Debug", &rendered_request, true);
    assert!(
        rendered_request == "AgentObservationRequest(<redacted>)",
        "observation request Debug shape mismatch"
    );
    let set = ReceiverObservationSet {
        token: job_token,
        instance: INSTANCE.to_owned(),
        session_id: PRIVATE_CANARIES[2].to_owned(),
        revision: 3,
        accepted_at_unix_ms: Some(1_000),
        progressing_at_unix_ms: Some(1_100),
        latest_progress_at_unix_ms: Some(1_100),
        completed_at_unix_ms: Some(1_200),
        authorized_at_unix_ms: 1_300,
    };
    let rendered_set = format!("{set:?}");
    assert_private_absent("observation set Debug", &rendered_set, true);
    assert!(
        rendered_set == "ReceiverObservationSet(<redacted>)",
        "observation set Debug shape mismatch"
    );
    for error in all_observation_errors() {
        assert_private_absent("observation error", &format!("{error:?}: {error}"), true);
    }
    for rendered in [
        format!("{request:?}"),
        format!("{set:?}"),
        format!("{job_token:?}"),
    ] {
        assert_private_absent("observation debug", &rendered, true);
    }

    let diagnostic =
        std::fs::read_to_string(repository_root().join("src/tui/app_brain/receiver/diagnostic.rs"))
            .expect("diagnostic source");
    for private_field in [
        "token",
        "prompt",
        "body",
        "message",
        "response",
        "sender",
        "recipient",
        "credential",
        "path",
        "url",
        "uri",
        "host",
        "address",
        "snapshot",
        "transcript",
    ] {
        assert!(
            !diagnostic.contains(private_field),
            "diagnostic names {private_field}"
        );
    }
}

#[test]
fn submit_tool_and_stop_producers_keep_private_content_out_of_observations_and_output() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let observation = observation_path(&temporary, "observation.json");
    let state_db = temporary.path().join("state.db");
    let responses = temporary.path().join("responses");
    create_active_session(&state_db, "claude");

    let submit = serde_json::json!({
        "hook_event_name": "UserPromptSubmit",
        "session_id": SESSION,
        "prompt_id": "privacy-receiver-turn",
        "prompt": format!("{}\n<!-- brain:receiver-job-token={TOKEN} -->", PRIVATE_CANARIES[0]),
        "body": PRIVATE_CANARIES[1],
        "response": PRIVATE_CANARIES[2],
        "recipient": PRIVATE_CANARIES[3],
        "credential": PRIVATE_CANARIES[4],
        "sender": SENDER_CANARY,
        "local_path": LOCAL_PATH_CANARY,
        "private_host": PRIVATE_HOST_CANARY,
    });
    assert_safe_process(&run_bridge(&observation, "claude", &submit));
    assert_safe_snapshot(&observation);

    let tool = serde_json::json!({
        "hook_event_name": "PostToolUse",
        "session_id": SESSION,
        "prompt_id": "privacy-receiver-turn",
        "tool_use_id": "privacy-turn",
        "turn_id": "privacy-turn",
        "prompt": PRIVATE_CANARIES[0],
        "body": PRIVATE_CANARIES[1],
        "response": PRIVATE_CANARIES[2],
        "recipient": PRIVATE_CANARIES[3],
        "credential": PRIVATE_CANARIES[4],
        "sender": SENDER_CANARY,
        "local_path": LOCAL_PATH_CANARY,
        "private_host": PRIVATE_HOST_CANARY,
    });
    assert_safe_process(&run_bridge(&observation, "claude", &tool));
    assert_safe_snapshot(&observation);
    std::thread::sleep(std::time::Duration::from_millis(2));
    let later_tool = serde_json::json!({
        "hook_event_name": "PostToolUse",
        "session_id": SESSION,
        "prompt_id": "privacy-receiver-turn",
        "tool_use_id": "privacy-turn-later",
        "turn_id": "privacy-turn-later",
        "prompt": PRIVATE_CANARIES[0],
        "body": PRIVATE_CANARIES[1],
        "response": PRIVATE_CANARIES[2],
        "recipient": PRIVATE_CANARIES[3],
        "credential": PRIVATE_CANARIES[4],
        "sender": SENDER_CANARY,
        "local_path": LOCAL_PATH_CANARY,
        "private_host": PRIVATE_HOST_CANARY,
    });
    assert_safe_process(&run_bridge(&observation, "claude", &later_tool));
    assert_safe_snapshot(&observation);
    let pulsed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&observation).unwrap()).unwrap();
    assert!(
        pulsed["revision"].as_u64() == Some(3),
        "progress snapshot revision mismatch"
    );
    assert!(
        pulsed["turn_id"].as_str() == Some("privacy-turn-later"),
        "progress snapshot turn category mismatch"
    );
    assert!(pulsed["latest_progress_at_unix_ms"].as_u64().is_some());

    let stop = serde_json::json!({
        "session_id": SESSION,
        "turn_id": "privacy-turn-final",
        "last_assistant_message": PRIVATE_CANARIES[2],
        "prompt": PRIVATE_CANARIES[0],
        "body": PRIVATE_CANARIES[1],
        "recipient": PRIVATE_CANARIES[3],
        "credential": PRIVATE_CANARIES[4],
        "sender": SENDER_CANARY,
        "local_path": LOCAL_PATH_CANARY,
        "private_host": PRIVATE_HOST_CANARY,
    });
    let output = run_stop_hook(&observation, &state_db, &responses, "claude", &stop);
    assert_safe_process(&output);
    assert_safe_snapshot(&observation);
    let artifact: serde_json::Value = serde_json::from_slice(
        &std::fs::read(responses.join(format!("{INSTANCE}.json"))).expect("completion artifact"),
    )
    .expect("completion JSON");
    assert_trusted_completion_artifact(&artifact);
}

#[test]
fn pi_extension_submit_tool_and_settled_paths_do_not_log_or_snapshot_private_content() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let root = temporary.path().join("workspace");
    std::fs::create_dir_all(&root).expect("workspace root");
    let observation = observation_path(&temporary, "pi-observation.json");
    let state_db = temporary.path().join("pi-state.db");
    let responses = temporary.path().join("pi-responses");
    create_active_session(&state_db, "pi");
    let repository = repository_root();
    let mut cmd = Command::new(javascript_runtime());
    cmd.arg(repository.join("tests/fixtures/pi/extension_harness.js"))
        .arg(repository.join("scripts/pi_brain_extension.ts"))
        .arg("external_observation_privacy")
        .env("BRAIN_WORKSPACE_ID", WORKSPACE)
        .env("BRAIN_WORKSPACE", "privacy-workspace")
        .env("BRAIN_ROOT", &root)
        .env("BRAIN_ACTOR_ID", "privacy-actor")
        .env("BRAIN_CHANNEL", "email")
        .env("BRAIN_AGENT_KIND", "pi")
        .env("BRAIN_INSTANCE_ID", INSTANCE)
        .env("BRAIN_PID", "42")
        .env("BRAIN_STATE_DB", &state_db)
        .env("BRAIN_RESPONSE_DIR", &responses)
        .env("BRAIN_RESPONSE_ID", INSTANCE)
        .env("BRAIN_RECEIVER_JOB_TOKEN", TOKEN)
        .env("BRAIN_RECEIVER_OBSERVATION_PATH", &observation)
        .env("TEST_RECEIVER_SESSION_ID", SESSION)
        .env("TEST_PROMPT_CANARY", PRIVATE_CANARIES[0])
        .env("TEST_BODY_CANARY", PRIVATE_CANARIES[1])
        .env("TEST_RESPONSE_CANARY", PRIVATE_CANARIES[2])
        .env("TEST_RECIPIENT_CANARY", PRIVATE_CANARIES[3])
        .env("TEST_CREDENTIAL_CANARY", PRIVATE_CANARIES[4])
        .env("TEST_SENDER_CANARY", SENDER_CANARY)
        .env("TEST_LOCAL_PATH_CANARY", LOCAL_PATH_CANARY)
        .env("TEST_PRIVATE_HOST_CANARY", PRIVATE_HOST_CANARY);
    #[cfg(unix)]
    let _grant = {
        use fs2::FileExt as _;
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let bundle = temporary.path().join("grant-bundle");
        let lifecycle = bundle.join("lifecycle");
        std::fs::create_dir_all(&lifecycle).unwrap();
        std::fs::set_permissions(&bundle, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&lifecycle, std::fs::Permissions::from_mode(0o700)).unwrap();
        for name in [
            "agent_session_start_hook.py",
            "agent_session_stop_hook.py",
            "receiver_observation_bridge.py",
        ] {
            std::fs::copy(repository.join("scripts").join(name), lifecycle.join(name)).unwrap();
        }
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
        let nonce = "test-pi-privacy-nonce";
        let mut grant = serde_json::json!({
            "schema_version": 1,
            "launch_nonce": nonce,
            "generation": 1,
            "role": "receiver",
            "owner_lock_id": lock_id,
            "workspace_id": WORKSPACE,
            "actor_id": "privacy-actor",
            "channel": "email",
            "frontend": "pi",
            "instance_id": INSTANCE,
            "pid": 42,
            "response_id": INSTANCE,
        });
        let grant_path = lifecycle.join("grant.json");
        owned::own_grant(&lifecycle, &mut grant);
        std::fs::write(&grant_path, serde_json::to_vec(&grant).unwrap()).unwrap();
        std::fs::set_permissions(&grant_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        cmd.env("BRAIN_LIFECYCLE_DIR", &lifecycle)
            .env("BRAIN_LAUNCH_NONCE", nonce);
        lock
    };
    let output = cmd.output().expect("run pi privacy harness");
    assert_safe_process(&output);
    assert_safe_snapshot(&observation);
    let artifact: serde_json::Value = serde_json::from_slice(
        &std::fs::read(responses.join(format!("{INSTANCE}.json"))).expect("completion artifact"),
    )
    .expect("completion JSON");
    assert_trusted_completion_artifact(&artifact);
}

const fn all_observation_errors() -> [AgentObservationError; 14] {
    [
        AgentObservationError::InvalidIdentifier,
        AgentObservationError::WrongPath,
        AgentObservationError::PlaceholderSession,
        AgentObservationError::OwnershipUnavailable,
        AgentObservationError::SessionOwnership,
        AgentObservationError::InvalidFileType,
        AgentObservationError::InvalidPermissions,
        AgentObservationError::SnapshotTooLarge,
        AgentObservationError::TruncatedSnapshot,
        AgentObservationError::MalformedSnapshot,
        AgentObservationError::IdentityMismatch,
        AgentObservationError::SessionMismatch,
        AgentObservationError::RevisionRegression,
        AgentObservationError::AmbiguousLifecycle,
    ]
}
