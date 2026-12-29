//! Integration tests for Task 9 + D49–D51: reversible 0.122.0 session-grant
//! bridge & registry v4 <-> v5 migration, M2-F5 `minimum_settler_epoch`, and
//! Control Protocol v3 wire fencing.

use std::io::Write as _;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use brain::server::control::{CONTROL_PROTOCOL_VERSION, ControlListener, ControlResponse, ControlServer};
use brain::server::lifecycle::{ServerGeneration, ServerPaths};
use brain::startup_migration::pending::build_pending_record;
use brain::workspace::{REGISTRY_SCHEMA_VERSION, RegistryStore};
use serde_json::{Value, json};

use super::Fixture;

#[test]
fn session_grant_up_down_round_trip_is_reversible_and_preserves_registry_fields() {
    let fixture = Fixture::new();

    // Seed an M1 workspace (schema v4, frozen M1 hooks from assets/m2/*, extra env secret).
    let env_path = fixture.xdg_config.join("brain/env.json");
    let mut env_doc: Value = serde_json::from_slice(&std::fs::read(&env_path).unwrap()).unwrap();
    env_doc["schema_version"] = json!(4);
    env_doc["workspaces"]["family"]["aliases"] = json!(["fam"]);
    env_doc["workspaces"]["family"]["env"]["custom_key"] = json!("keep-me");
    std::fs::write(&env_path, serde_json::to_vec_pretty(&env_doc).unwrap()).unwrap();

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let m1_start = std::fs::read(
        manifest_dir.join("src/startup_migration/assets/m2/agent_session_start_hook.py"),
    )
    .unwrap();
    let m2_start = std::fs::read(manifest_dir.join("scripts/agent_session_start_hook.py")).unwrap();
    let hooks_dir = fixture.family.join(".brain/hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();
    std::fs::write(hooks_dir.join("agent_session_start_hook.py"), &m1_start).unwrap();

    // Stamp at 0.121.29 so 0.122.0 runs the forward upgrade.
    let stamp_path = fixture.xdg_config.join("brain/migrations/version");
    std::fs::create_dir_all(stamp_path.parent().unwrap()).unwrap();
    std::fs::write(&stamp_path, "0.121.29\n").unwrap();

    // 1. Forward upgrade (0.121.29 -> 0.122.0) installs M2 hooks and upgrades env.json to v5.
    let up = fixture.run(&["workspace", "list"]);
    assert!(
        up.status.success(),
        "upgrade failed: {}",
        String::from_utf8_lossy(&up.stderr)
    );
    let after_up: Value = serde_json::from_slice(&std::fs::read(&env_path).unwrap()).unwrap();
    assert_eq!(after_up["schema_version"], json!(REGISTRY_SCHEMA_VERSION));
    assert_eq!(after_up["workspaces"]["family"]["aliases"], json!(["fam"]));
    assert_eq!(
        after_up["workspaces"]["family"]["env"]["custom_key"],
        json!("keep-me")
    );
    assert_eq!(
        std::fs::read(hooks_dir.join("agent_session_start_hook.py")).unwrap(),
        m2_start,
        "forward upgrade must install M2 grant-aware start hook"
    );

    // 2. Idempotent re-run at 0.122.0 preserves v5 and M2 hooks without oscillating.
    let up2 = fixture.run(&["workspace", "list"]);
    assert!(up2.status.success());
    assert_eq!(
        std::fs::read(hooks_dir.join("agent_session_start_hook.py")).unwrap(),
        m2_start
    );

    // 3. Explicit downgrade (0.122.0 -> 0.121.29) restores exact M1 hooks AND downgrades env.json to v4.
    let down = fixture.acknowledged_down("0.121.29");
    assert!(
        down.status.success(),
        "downgrade failed: {}",
        String::from_utf8_lossy(&down.stderr)
    );
    let after_down: Value = serde_json::from_slice(&std::fs::read(&env_path).unwrap()).unwrap();
    assert_eq!(after_down["schema_version"], json!(4));
    assert_eq!(
        after_down["workspaces"]["family"]["env"]["custom_key"],
        json!("keep-me")
    );
    assert_eq!(
        std::fs::read(hooks_dir.join("agent_session_start_hook.py")).unwrap(),
        m1_start,
        "downgrade to 0.121.29 must restore exact frozen M1 start hook bytes"
    );
}

#[test]
fn pending_record_emits_minimum_settler_epoch_for_epoch_three_deferrals() {
    let record = build_pending_record(
        None,
        "0.121.29",
        "0.122.0",
        2,
        3,
        &"a".repeat(64),
        "2026-12-19T00:00:00Z",
    );
    assert_eq!(record.minimum_settler_epoch, Some(3));
    let serialized = serde_json::to_string(&record).unwrap();
    assert!(
        serialized.contains(r#""minimum_settler_epoch":3"#),
        "serialized pending.json must include minimum_settler_epoch for M2-F5: {serialized}"
    );
}

#[test]
fn control_protocol_v4_wire_fence_rejects_older_registers_and_allows_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = ServerPaths::from_home(tmp.path());
    std::fs::create_dir_all(paths.directory()).unwrap();
    let generation = ServerGeneration::new();
    let server = Arc::new(Mutex::new(ControlServer::new(
        generation,
        RegistryStore::from_path(tmp.path().join("env.json")),
        tmp.path().to_path_buf(),
    )));
    let listener = ControlListener::bind(&paths).expect("bind control socket");

    // Helper to send one raw JSON frame while pumping the nonblocking listener.
    let send_raw = |raw: &str| -> ControlResponse {
        let mut stream = UnixStream::connect(paths.control_socket()).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream.write_all(raw.as_bytes()).unwrap();
        stream.write_all(b"\n").unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let _ = listener.drain(&server).expect("drain");
        brain::server::control::codec::read(&mut stream).expect("decode response")
    };

    // 1. Raw unversioned v2 Register frame is REJECTED with zero leases created.
    let v2_register = json!({
        "action": "register",
        "generation": generation,
        "lease_id": uuid::Uuid::new_v4().to_string(),
        "workspace_id": "11111111-1111-4111-8111-111111111111",
        "canonical_name": "family",
        "ingress_id": uuid::Uuid::new_v4().to_string(),
        "tui_pid": std::process::id(),
        "resolved_root": tmp.path(),
    })
    .to_string();
    let resp = send_raw(&v2_register);
    assert!(
        matches!(resp, ControlResponse::Rejected { .. }),
        "raw unversioned v2 register must be rejected on v4 wire, got: {resp:?}"
    );

    // 2. Versioned frame claiming protocol_version=2 is REJECTED.
    let wrong_ver = json!({
        "protocol_version": 2,
        "request": { "action": "snapshot" }
    })
    .to_string();
    let resp_wrong = send_raw(&wrong_ver);
    assert!(
        matches!(resp_wrong, ControlResponse::Rejected { .. }),
        "protocol_version=2 frame must be rejected, got: {resp_wrong:?}"
    );

    // A 0.124 TUI speaks version 3 and must not get a lease.
    let v3_register = json!({
        "protocol_version": 3,
        "request": serde_json::from_str::<serde_json::Value>(&v2_register).unwrap(),
    })
    .to_string();
    assert!(matches!(
        send_raw(&v3_register),
        ControlResponse::Rejected { message } if message.contains("incompatible server control protocol 3")
    ));

    // 3. Read-only Snapshot frame succeeds and reports CONTROL_PROTOCOL_VERSION (4) with 0 leases.
    let snap = send_raw(r#"{"action":"snapshot"}"#);
    match snap {
        ControlResponse::Snapshot(snapshot) => {
            assert_eq!(snapshot.protocol_version, CONTROL_PROTOCOL_VERSION);
            assert_eq!(snapshot.live_leases, 0);
        }
        other => panic!("expected Snapshot response, got: {other:?}"),
    }
}

#[test]
fn d53_xdg_precedence_schema3_hoist_unknown_fields_and_malformed_refusal() {
    let fixture = Fixture::new();

    // 1. Conflicting HOME vs distinct XDG_CONFIG_HOME registries: XDG_CONFIG_HOME
    //    is active; HOME/.config/brain/env.json MUST remain untouched while XDG
    //    upgrades to v5 and hoists schema-3 per-workspace brain_receiver_public_url!
    let alt_xdg = fixture.home.join("alt-xdg");
    let xdg_env = alt_xdg.join("brain/env.json");
    let home_env = fixture.home.join(".config/brain/env.json");
    std::fs::create_dir_all(xdg_env.parent().unwrap()).unwrap();
    std::fs::create_dir_all(home_env.parent().unwrap()).unwrap();

    let mut xdg_doc: Value = serde_json::from_slice(&std::fs::read(&home_env).unwrap()).unwrap();
    xdg_doc["schema_version"] = json!(3);
    xdg_doc["workspaces"]["family"]["env"]["brain_receiver_public_url"] =
        json!("https://receiver.example.test");
    xdg_doc["workspaces"]["family"]["env"]["future_compat_flag"] = json!(true);
    std::fs::write(&xdg_env, serde_json::to_vec_pretty(&xdg_doc).unwrap()).unwrap();

    let mut home_doc = xdg_doc.clone();
    home_doc["schema_version"] = json!(4);
    let home_before = serde_json::to_vec_pretty(&home_doc).unwrap();
    std::fs::write(&home_env, &home_before).unwrap();

    let stamp_path = alt_xdg.join("brain/migrations/version");
    std::fs::create_dir_all(stamp_path.parent().unwrap()).unwrap();
    std::fs::write(&stamp_path, "0.121.29\n").unwrap();

    let run_with_alt_xdg = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_brain"))
            .args(args)
            .env("HOME", &fixture.home)
            .env("XDG_CONFIG_HOME", &alt_xdg)
            .env("NO_COLOR", "1")
            .env_remove("BRAIN_WORKSPACE_ID")
            .env_remove("BRAIN_WORKSPACE")
            .env_remove("BRAIN_REQUIRE_WORKSPACE")
            .output()
            .expect("run brain with alt XDG_CONFIG_HOME")
    };

    let up = run_with_alt_xdg(&["workspace", "list"]);
    assert!(
        up.status.success(),
        "schema-3 XDG upgrade failed: {}",
        String::from_utf8_lossy(&up.stderr)
    );
    let xdg_after: Value = serde_json::from_slice(&std::fs::read(&xdg_env).unwrap()).unwrap();
    assert_eq!(xdg_after["schema_version"], json!(REGISTRY_SCHEMA_VERSION));
    assert_eq!(
        xdg_after["env"]["brain_receiver_public_url"],
        json!("https://receiver.example.test"),
        "schema-3 per-workspace brain_receiver_public_url must hoist to top-level env"
    );
    assert_eq!(
        xdg_after["workspaces"]["family"]["env"]["future_compat_flag"],
        json!(true),
        "compatible unknown env fields must survive upgrade"
    );
    assert_eq!(
        std::fs::read(&home_env).unwrap(),
        home_before,
        "inactive HOME registry must remain byte-for-byte untouched when XDG_CONFIG_HOME is active"
    );

    // 2. Malformed active registry fails closed before mutating hooks or stamp.
    let malformed = b"{not valid json\n";
    std::fs::write(&xdg_env, malformed).unwrap();
    std::fs::write(&stamp_path, "0.121.29\n").unwrap();
    let bad = run_with_alt_xdg(&["workspace", "list"]);
    assert!(!bad.status.success(), "malformed registry must fail closed");
    assert_eq!(std::fs::read(&xdg_env).unwrap(), malformed);
    assert_eq!(std::fs::read_to_string(&stamp_path).unwrap().trim(), "0.121.29");

    // 3. Schema-2 markdown_to_pdf_path hoist, 0600 permissions, and downgrade under distinct XDG_CONFIG_HOME.
    let mut schema2_doc = xdg_doc.clone();
    schema2_doc["schema_version"] = json!(2);
    if let Some(obj) = schema2_doc.as_object_mut() {
        obj.remove("env");
    }
    schema2_doc["workspaces"]["family"]["env"]["markdown_to_pdf_path"] =
        json!("/opt/tools/markdown-to-pdf");
    std::fs::write(&xdg_env, serde_json::to_vec_pretty(&schema2_doc).unwrap()).unwrap();
    std::fs::write(&stamp_path, "0.121.29\n").unwrap();
    let up2 = run_with_alt_xdg(&["workspace", "list"]);
    assert!(
        up2.status.success(),
        "schema-2 XDG upgrade failed: {}",
        String::from_utf8_lossy(&up2.stderr)
    );
    let xdg_v5: Value = serde_json::from_slice(&std::fs::read(&xdg_env).unwrap()).unwrap();
    assert_eq!(xdg_v5["schema_version"], json!(REGISTRY_SCHEMA_VERSION));
    assert_eq!(
        xdg_v5["env"]["markdown_to_pdf_path"],
        json!("/opt/tools/markdown-to-pdf")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&xdg_env).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "upgraded env.json must be mode 0600");
    }

    // 4. Downgrade under distinct XDG_CONFIG_HOME reverts XDG env.json to v4 without touching HOME.
    let down = run_with_alt_xdg(&[
        "__migrate",
        "--from-version",
        env!("CARGO_PKG_VERSION"),
        "--to-version",
        "0.121.29",
        "--installer-refresh-protocol",
        "1",
    ]);
    assert!(
        down.status.success(),
        "XDG downgrade failed: {}",
        String::from_utf8_lossy(&down.stderr)
    );
    let xdg_v4: Value = serde_json::from_slice(&std::fs::read(&xdg_env).unwrap()).unwrap();
    assert_eq!(xdg_v4["schema_version"], json!(4));
    assert_eq!(
        std::fs::read(&home_env).unwrap(),
        home_before,
        "downgrade under XDG_CONFIG_HOME must leave HOME env.json untouched"
    );

    // 5. Missing active XDG with existing HOME env.json must NOT fall back to HOME.
    std::fs::remove_file(&xdg_env).unwrap();
    std::fs::write(&stamp_path, "0.121.29\n").unwrap();
    let _no_fallback = run_with_alt_xdg(&["workspace", "list"]);
    assert_eq!(
        std::fs::read(&home_env).unwrap(),
        home_before,
        "missing active XDG registry must never fall back to or mutate HOME env.json"
    );

    // 6. Symlinked workspace root is refused before any write.
    #[cfg(unix)]
    {
        let real_target = fixture.home.join("symlink-target-ws");
        std::fs::create_dir_all(&real_target).unwrap();
        let link_root = fixture.home.join("symlink-ws");
        std::os::unix::fs::symlink(&real_target, &link_root).unwrap();
        let sym_doc = json!({
            "schema_version": 4,
            "default_workspace": "sym",
            "workspaces": {
                "sym": {
                    "workspace_id": "33333333-3333-4333-8333-333333333333",
                    "root": link_root.to_string_lossy(),
                    "aliases": [],
                    "local_user_id": "pablo",
                    "receiver_enabled": false,
                    "env": {}
                }
            }
        });
        std::fs::write(&xdg_env, serde_json::to_vec_pretty(&sym_doc).unwrap()).unwrap();
        std::fs::write(&stamp_path, "0.121.29\n").unwrap();
        let sym_run = run_with_alt_xdg(&["workspace", "list"]);
        assert!(
            !sym_run.status.success(),
            "symlinked workspace root must be refused before any write"
        );
        let after_sym: Value = serde_json::from_slice(&std::fs::read(&xdg_env).unwrap()).unwrap();
        assert_eq!(after_sym["schema_version"], json!(4));
    }
}

#[test]
fn session_grant_patch_upgrade_from_0_122_59_and_0_122_60_reconciles_while_refusing_edits_and_symlinks()
{
    let fixture = Fixture::new();
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    // First upgrade the fixture to current v5 layout cleanly.
    let initial = fixture.run(&["workspace", "list"]);
    assert!(
        initial.status.success(),
        "initial setup failed: {}",
        String::from_utf8_lossy(&initial.stderr)
    );

    let hooks_dir = fixture.family.join(".brain/hooks");
    let stamp_path = fixture.xdg_config.join("brain/migrations/version");
    let current_start =
        std::fs::read(manifest_dir.join("scripts/agent_session_start_hook.py")).unwrap();
    let v59_start = std::fs::read(
        manifest_dir.join("tests/fixtures/startup_migration/v0_122_59/agent_session_start_hook.py"),
    )
    .unwrap();
    let v59_opencode = std::fs::read(
        manifest_dir.join("tests/fixtures/startup_migration/v0_122_59/opencode_brain_plugin.js"),
    )
    .unwrap();
    let v60_opencode = std::fs::read(
        manifest_dir.join("tests/fixtures/startup_migration/v0_122_60/opencode_brain_plugin.js"),
    )
    .unwrap();

    // 1. Existing 0.122.59 workspace upgrades cleanly to current managed scripts.
    std::fs::write(hooks_dir.join("agent_session_start_hook.py"), &v59_start).unwrap();
    std::fs::write(hooks_dir.join("opencode_brain_plugin.js"), &v59_opencode).unwrap();
    std::fs::write(&stamp_path, "0.122.59\n").unwrap();

    let up_59 = fixture.run(&["workspace", "list"]);
    assert!(
        up_59.status.success(),
        "0.122.59 -> current upgrade must succeed: {}",
        String::from_utf8_lossy(&up_59.stderr)
    );
    assert_eq!(
        std::fs::read(hooks_dir.join("agent_session_start_hook.py")).unwrap(),
        current_start
    );
    assert!(!hooks_dir.join("opencode_brain_plugin.js").exists());

    // 2. Existing 0.122.60 workspace upgrades cleanly to current managed scripts.
    std::fs::write(hooks_dir.join("opencode_brain_plugin.js"), &v60_opencode).unwrap();
    std::fs::write(&stamp_path, "0.122.60\n").unwrap();

    let up_60 = fixture.run(&["workspace", "list"]);
    assert!(
        up_60.status.success(),
        "0.122.60 -> current upgrade must succeed: {}",
        String::from_utf8_lossy(&up_60.stderr)
    );
    assert!(!hooks_dir.join("opencode_brain_plugin.js").exists());

    // 3. Unrecognized user edits still fail closed without overwriting the file.
    let mut edited_start = v59_start;
    edited_start.extend_from_slice(b"\n# user local customization\n");
    std::fs::write(hooks_dir.join("agent_session_start_hook.py"), &edited_start).unwrap();
    std::fs::write(&stamp_path, "0.122.59\n").unwrap();

    let rejected_edit = fixture.run(&["workspace", "list"]);
    assert!(
        !rejected_edit.status.success(),
        "unrecognized user edit must fail closed"
    );
    assert!(
        String::from_utf8_lossy(&rejected_edit.stderr)
            .contains("refusing to overwrite modified managed file"),
        "expected modified-file refusal, got: {}",
        String::from_utf8_lossy(&rejected_edit.stderr)
    );
    assert_eq!(
        std::fs::read(hooks_dir.join("agent_session_start_hook.py")).unwrap(),
        edited_start
    );

    // Restore valid start hook, then verify a symlinked extension pointing at valid bytes still fails closed.
    std::fs::write(hooks_dir.join("agent_session_start_hook.py"), &current_start).unwrap();
    #[cfg(unix)]
    {
        let external = fixture.home.join("recognized-target-extension.ts");
        let extension_path = hooks_dir.join("pi_brain_extension.ts");
        std::fs::rename(&extension_path, &external).unwrap();
        std::os::unix::fs::symlink(&external, &extension_path).unwrap();
        std::fs::write(&stamp_path, "0.122.59\n").unwrap();

        let rejected_symlink = fixture.run(&["workspace", "list"]);
        assert!(
            !rejected_symlink.status.success(),
            "symlinked managed extension must fail closed even when target bytes are recognized"
        );
        assert!(
            String::from_utf8_lossy(&rejected_symlink.stderr)
                .contains("refusing symlinked managed lifecycle path"),
            "expected symlink refusal, got: {}",
            String::from_utf8_lossy(&rejected_symlink.stderr)
        );
        assert!(
            std::fs::symlink_metadata(&extension_path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
}
