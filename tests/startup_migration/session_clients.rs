//! Task 5 characterization: frozen M1 managed assets and mixed-client boundaries
//! (D49–D51).

use std::path::Path;

use sha2::{Digest as _, Sha256};

use super::Fixture;

fn sha256_hex(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[test]
fn frozen_m1_assets_under_m2_match_pinned_sha256_and_preserve_older_m1_set() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let m2_dir = manifest_dir.join("src/startup_migration/assets/m2");
    let m1_dir = manifest_dir.join("src/startup_migration/assets/m1");
    let scripts_dir = manifest_dir.join("scripts");

    let pinned_m2: [(&str, &str); 5] = [
        (
            "agent_session_start_hook.py",
            "fd33eb44b85f4d344bd37cb31513e472c013b5a1d50154431494bc567c7fd9e4",
        ),
        (
            "agent_session_stop_hook.py",
            "87203c63ac978ad044b8bd8ca611295dbc214927d7cbe7e1ad7958824ef64024",
        ),
        (
            "opencode_brain_plugin.js",
            "241e5e83ad66682af0989feb0cc8611478600a1387692148459424e4ac70dcce",
        ),
        (
            "pi_brain_extension.ts",
            "52cb97067d4a7fd90af5e71a3b9d2300766799e9aa57ff101e926ecd2401d70f",
        ),
        (
            "receiver_observation_bridge.py",
            "06c2a2430efb28afb93ac1ed1f6668d0723d6c3331dee3416fc3e4413ebe24e6",
        ),
    ];

    let pinned_m1: [(&str, &str); 5] = [
        (
            "agent_session_start_hook.py",
            "a28ed0241c23de41e6af5b4a15bb093304e59c6d0de1c73b2f9c3feae0fcef91",
        ),
        (
            "agent_session_stop_hook.py",
            "87203c63ac978ad044b8bd8ca611295dbc214927d7cbe7e1ad7958824ef64024",
        ),
        (
            "opencode_brain_plugin.js",
            "3f128c470bf68e204f5db3eb34f233d1d71dce76e9fa90f109af38c8451dbad5",
        ),
        (
            "pi_brain_extension.ts",
            "60d00fcadf7783c71b13de034f99187d0d77d28caae54c34dbc7443df0f65209",
        ),
        (
            "receiver_observation_bridge.py",
            "06c2a2430efb28afb93ac1ed1f6668d0723d6c3331dee3416fc3e4413ebe24e6",
        ),
    ];

    for (name, expected) in pinned_m2 {
        let frozen_path = m2_dir.join(name);
        assert_eq!(
            sha256_hex(&frozen_path),
            expected,
            "frozen M1 asset src/startup_migration/assets/m2/{name} digest drifted"
        );
    }

    // After Task 9's grant cutover, every M2 bridge script differs from frozen M1 assets/m2/*.
    for grant_updated in [
        "agent_session_start_hook.py",
        "agent_session_stop_hook.py",
        "receiver_observation_bridge.py",
        "pi_brain_extension.ts",
    ] {
        assert_ne!(
            std::fs::read(m2_dir.join(grant_updated)).unwrap(),
            std::fs::read(scripts_dir.join(grant_updated)).unwrap(),
            "scripts/{grant_updated} must carry the M2 grant check after Task 9 cutover"
        );
    }

    for (name, expected) in pinned_m1 {
        let older_path = m1_dir.join(name);
        assert_eq!(
            sha256_hex(&older_path),
            expected,
            "older pre-M1 asset src/startup_migration/assets/m1/{name} must stay preserved"
        );
    }

    // Confirm the three M1-changed files differ from the older pre-M1 set.
    for changed in [
        "agent_session_start_hook.py",
        "opencode_brain_plugin.js",
        "pi_brain_extension.ts",
    ] {
        assert_ne!(
            std::fs::read(m1_dir.join(changed)).unwrap(),
            std::fs::read(m2_dir.join(changed)).unwrap(),
            "expected M1 layout to differ from pre-M1 layout for {changed}"
        );
    }
}

#[test]
fn baseline_skill_done_route_creates_signal_without_registered_slot() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let ws = brain::workspace::WorkspaceContext::new(
        temp.path(),
        brain::workspace::WorkspaceId::new(),
        brain::workspace::WorkspaceName::parse("personal").unwrap(),
        &root,
        "pablo",
        temp.path(),
    )
    .expect("workspace");

    // Task 14: /session/done returns harmless 200 without creating a signal
    // file for an unregistered token, and writes only for a registered slot.
    let token = "unregistered-baseline-token-1";
    let (status, _body) =
        brain::server::routes::session::done(&ws, &format!(r#"{{"token":"{token}"}}"#));
    assert_eq!(
        status, 200,
        "unregistered /session/done token must return harmless 200"
    );
    let signal_file =
        brain::skill_session::signal::done_path(&ws, token).expect("valid signal path");
    assert!(
        !signal_file.exists(),
        "unregistered /session/done token must not write a signal file"
    );

    let registered = "registered-slot-token-1";
    brain::skill_session::signal::register_slot(&ws, registered, 1, "cap-1")
        .expect("register slot");
    let (status, _body) = brain::server::routes::session::done_authorized(
        &ws,
        "cap-1",
        &format!(r#"{{"token":"{registered}"}}"#),
    );
    assert_eq!(status, 200);
    let registered_file =
        brain::skill_session::signal::done_path(&ws, registered).expect("valid signal path");
    assert!(
        registered_file.is_file(),
        "registered /session/done slot must write its signal file"
    );
}

#[test]
fn baseline_schema_five_and_minimum_settler_epoch_fence_predecessor_binary() {
    let fixture = Fixture::new();

    // 1. Seed initial M1 hooks + version stamp via ordinary run.
    let init = fixture.run(&["workspace", "list"]);
    assert!(
        init.status.success(),
        "initial workspace list failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    let hook_path = fixture.family.join(".brain/hooks/agent_session_start_hook.py");
    assert!(hook_path.is_file(), "M1 hook installed");
    let simulated_m2_hook = [
        std::fs::read(&hook_path).unwrap(),
        b"\n# M2_GRANT_BRIDGE_MARKER\n".to_vec(),
    ]
    .concat();
    std::fs::write(&hook_path, &simulated_m2_hook).unwrap();

    let stamp_path = fixture.xdg_config.join("brain/migrations/version");
    std::fs::write(&stamp_path, "0.122.0\n").unwrap();

    // 2. Characterize future-schema fence: bumping env.json schema_version to 6
    // causes the current v5 binary to fail closed before rewriting hooks or stamp.
    let env_path = fixture.xdg_config.join("brain/env.json");
    let mut env_doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&env_path).unwrap()).unwrap();
    env_doc["schema_version"] = serde_json::json!(6);
    let v6_bytes = serde_json::to_vec_pretty(&env_doc).unwrap();
    std::fs::write(&env_path, &v6_bytes).unwrap();

    let blocked = fixture.run(&["workspace", "list"]);
    assert!(
        !blocked.status.success(),
        "current v5 binary must refuse schema_version=6 registry"
    );
    assert_eq!(
        std::fs::read(&env_path).unwrap(),
        v6_bytes,
        "schema_version=6 registry must remain untouched"
    );
    assert_eq!(
        std::fs::read_to_string(&stamp_path).unwrap().trim(),
        "0.122.0",
        "migrations/version must not regress when schema_version=6 refuses"
    );
    assert_eq!(
        std::fs::read(&hook_path).unwrap(),
        simulated_m2_hook,
        "M2 hook bytes must remain untouched when schema_version=6 refuses"
    );

    // D50: a future minimum settler epoch blocks before registry validation.
    let current_epoch = brain::startup_migration::compat::RUNTIME_COMPAT_EPOCH;
    let pending_path = fixture.home.join(".cache/brain/migrations/pending.json");
    std::fs::create_dir_all(pending_path.parent().unwrap()).unwrap();
    let pending_bytes = serde_json::to_vec_pretty(&serde_json::json!({
        "schema_version": 1,
        "from_version": env!("CARGO_PKG_VERSION"),
        "to_version": "0.999.0",
        "from_epoch": current_epoch,
        "required_epoch": current_epoch,
        "minimum_settler_epoch": current_epoch + 1,
        "target_sha256": "a".repeat(64),
        "created_at": "2026-12-19T00:00:00Z"
    }))
    .unwrap();
    std::fs::write(&pending_path, &pending_bytes).unwrap();

    let pending_blocked = fixture.run(&["workspace", "list"]);
    assert_eq!(
        pending_blocked.status.code(),
        Some(brain::startup_migration::pending::PENDING_MIGRATION_EXIT_CODE),
        "a future minimum settler epoch must block even when the required epoch is current"
    );
    assert_eq!(
        std::fs::read(&pending_path).unwrap(),
        pending_bytes,
        "pending.json with future minimum_settler_epoch must remain preserved on disk"
    );
}
