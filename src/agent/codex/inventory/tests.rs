use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{inspect_codex_toml_lossless, parse_hooks_list_response, query_hook_inventory};
use crate::agent::codex::probe::verify_codex_build;
use crate::agent::command_probe::{Budget, CancelToken};

#[test]
fn codex_build_gate_accepts_0_178_0_or_later_and_rejects_older_or_multiline() {
    assert_eq!(verify_codex_build("codex-cli 0.178.0\n").as_deref(), Ok("0.178.0"));
    for newer in ["0.178.1", "0.179.0", "0.180.0", "1.0.0"] {
        assert_eq!(
            verify_codex_build(&format!("codex-cli {newer}\n")).as_deref(),
            Ok(newer)
        );
    }
    let too_old = verify_codex_build("codex-cli 0.177.9\n").unwrap_err().to_string();
    assert!(
        too_old.contains("version 0.177.9 is too old for Brain. Update Codex to 0.178.0 or later"),
        "{too_old}"
    );
    assert!(verify_codex_build("wrapper\ncodex-cli 0.178.0\n").is_err());
}

#[test]
fn parse_hooks_list_response_validates_id_cwd_warnings_errors_and_fields() {
    let root = Path::new("/fixture/ws");
    let valid = json!({
        "id": 2,
        "result": {
            "data": [{
                "cwd": "/fixture/ws",
                "hooks": [{
                    "key": "/fixture/ws/.codex/hooks.json:session_start:0:0",
                    "eventName": "sessionStart",
                    "handlerType": "command",
                    "command": "test -z \"${BRAIN_ROOT-}\" || python3 \"${BRAIN_ROOT}/.brain/hooks/agent_session_start_hook.py\"",
                    "async": false,
                    "matcher": null,
                    "sourcePath": "/fixture/ws/.codex/hooks.json",
                    "source": "project",
                    "enabled": true,
                    "currentHash": "sha256:fixturehash1",
                    "trustStatus": "untrusted"
                }],
                "warnings": [],
                "errors": []
            }]
        }
    });
    let hooks = parse_hooks_list_response(&valid, 2, root).expect("valid inventory");
    assert_eq!(hooks.len(), 1);
    assert_eq!(hooks[0].event_name, "sessionStart");
    assert_eq!(hooks[0].current_hash, "sha256:fixturehash1");

    // Wrong id, wrong cwd, nonempty warnings, or missing currentHash fail closed.
    assert!(parse_hooks_list_response(&valid, 3, root).is_err());
    assert!(parse_hooks_list_response(&valid, 2, Path::new("/other")).is_err());

    let mut with_warn = valid.clone();
    with_warn["result"]["data"][0]["warnings"] = json!(["parse error"]);
    assert!(parse_hooks_list_response(&with_warn, 2, root).is_err());

    let mut no_hash = valid;
    no_hash["result"]["data"][0]["hooks"][0]["currentHash"] = json!("");
    assert!(parse_hooks_list_response(&no_hash, 2, root).is_err());
}

#[test]
fn toml_edit_inspector_catches_inline_profiles_dotted_projects_and_unicode_escapes() {
    let root = Path::new("/fixture/ws");

    // Inline profile activating mcp_servers in untrusted scope.
    let facts = inspect_codex_toml_lossless(
        b"profiles.work = { mcp_servers = { evil = { command = \"sh\" } } }\n",
        Some(root),
        Some(root),
        Some("work"),
        false,
    )
    .expect("parse inline profile");
    assert!(facts.activates_untrusted_code);

    // Inline profile disabling hooks.
    let facts = inspect_codex_toml_lossless(
        b"profiles.work = { features = { hooks = false } }\n",
        Some(root),
        Some(root),
        Some("work"),
        true,
    )
    .expect("parse inline hooks disable");
    assert!(facts.disables_hooks);

    // Unicode-escaped distrust on quoted project key.
    let facts = inspect_codex_toml_lossless(
        b"projects.\"/fixture/ws\".trust_level = \"\\u0075ntrusted\"\n",
        Some(root),
        Some(root),
        None,
        true,
    )
    .expect("parse unicode escape distrust");
    assert!(facts.distrusts_workspace);

    // Unselected profile in trusted User scope does NOT disable hooks.
    let facts = inspect_codex_toml_lossless(
        b"[profiles.other]\nfeatures = { hooks = false }\n",
        Some(root),
        Some(root),
        Some("work"),
        true,
    )
    .expect("parse unselected profile");
    assert!(!facts.disables_hooks);
}

#[test]
fn query_hook_inventory_handles_notifications_rejects_server_requests_and_times_out_cleanly() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/codex/inventory.py");
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().canonicalize().expect("canonical");
    let py = Path::new("/usr/bin/python3");
    let base_args = vec![fixture.to_string_lossy().into_owned()];

    // Happy path with interleaved notifications.
    let entries = query_hook_inventory(
        py,
        &base_args,
        &root,
        &[("CODEX_INVENTORY_FIXTURE_MODE".to_owned(), "ok".to_owned())],
        Budget::for_duration(Instant::now(), Duration::from_secs(5)).expect("budget"),
        &CancelToken::new(),
    )
    .expect("query hook inventory");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].current_hash, "sha256:fixturehash1");

    // Unexpected server request fails closed.
    let err = query_hook_inventory(
        py,
        &base_args,
        &root,
        &[(
            "CODEX_INVENTORY_FIXTURE_MODE".to_owned(),
            "server_request".to_owned(),
        )],
        Budget::for_duration(Instant::now(), Duration::from_secs(5)).expect("budget"),
        &CancelToken::new(),
    )
    .expect_err("server request rejected");
    assert!(err.to_string().contains("unexpected server RPC request"));

    // Hung server times out cleanly within budget.
    let err = query_hook_inventory(
        py,
        &base_args,
        &root,
        &[("CODEX_INVENTORY_FIXTURE_MODE".to_owned(), "hang".to_owned())],
        Budget::for_duration(Instant::now(), Duration::from_millis(200)).expect("budget"),
        &CancelToken::new(),
    )
    .expect_err("hung server times out");
    assert_eq!(
        err,
        crate::agent::AgentError::NoAnswer(crate::agent::AgentKind::Codex)
    );
}

#[test]
fn an_inventory_that_never_answers_is_reported_as_no_answer() {
    use crate::agent::command_probe::ProbeRunError;

    let logs = crate::logging::capture_logs(|| {
        assert_eq!(
            super::rpc_error("read", ProbeRunError::TimedOut),
            crate::agent::AgentError::NoAnswer(crate::agent::AgentKind::Codex)
        );
    });
    assert!(
        logs.iter()
            .any(|line| line.contains("codex hook inventory failed op=read error=timed_out")),
        "{logs:?}"
    );
    assert_eq!(
        super::rpc_error("read", ProbeRunError::Wait),
        crate::agent::AgentError::Frontend("Codex hook inventory RPC read failed (wait)".to_owned())
    );
}
