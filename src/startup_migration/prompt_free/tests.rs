use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::symlink;
use std::path::Path;

use super::{down, up};
use crate::workspace::{
    MachineRegistry, REGISTRY_SCHEMA_VERSION, RegistryStore, WorkspaceId, WorkspaceName,
    WorkspaceRecord,
};

fn register_workspaces(home: &Path, roots: &[(&str, &Path)]) {
    let mut workspaces = BTreeMap::new();
    let mut default_name = None;
    for (idx, (name_str, root)) in roots.iter().enumerate() {
        let name = WorkspaceName::parse(name_str).expect("valid name");
        if default_name.is_none() {
            default_name = Some(name.clone());
        }
        let id = WorkspaceId::parse(&format!(
            "11111111-1111-4111-8111-11111111111{}",
            idx + 1
        ))
        .expect("valid uuid");
        workspaces.insert(
            name,
            WorkspaceRecord {
                workspace_id: id,
                root: root.to_path_buf(),
                aliases: BTreeSet::new(),
                local_user_id: "pablo".to_owned(),
                receiver_enabled: false,
                env: serde_json::Map::new(),
            },
        );
    }
    let store = RegistryStore::from_path(home.join(".config/brain/env.json"));
    store
        .replace(&MachineRegistry {
            schema_version: REGISTRY_SCHEMA_VERSION,
            default_workspace: default_name.expect("at least one workspace"),
            workspaces,
            env: serde_json::Map::new(),
        })
        .expect("save registry");
}

fn seed_baseline_workspace(root: &Path) {
    std::fs::create_dir_all(root.join(".brain/hooks")).unwrap();
    std::fs::create_dir_all(root.join(".opencode/plugins")).unwrap();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::create_dir_all(root.join(".codex")).unwrap();
    std::fs::write(
        root.join(".brain/hooks/agent_session_start_hook.py"),
        include_bytes!("../assets/m1/agent_session_start_hook.py"),
    )
    .unwrap();
    std::fs::write(
        root.join(".brain/hooks/agent_session_stop_hook.py"),
        include_bytes!("../assets/m1/agent_session_stop_hook.py"),
    )
    .unwrap();
    std::fs::write(
        root.join(".brain/hooks/receiver_observation_bridge.py"),
        include_bytes!("../assets/m1/receiver_observation_bridge.py"),
    )
    .unwrap();
    std::fs::write(
        root.join(".brain/hooks/pi_brain_extension.ts"),
        include_bytes!("../assets/m1/pi_brain_extension.ts"),
    )
    .unwrap();
    std::fs::write(
        root.join(".opencode/plugins/brain.js"),
        include_bytes!("../assets/m1/opencode_brain_plugin.js"),
    )
    .unwrap();
    std::fs::write(
        root.join(".claude/settings.json"),
        serde_json::json!({
            "theme": "dark",
            "hooks": {}
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(root.join(".codex/hooks.json"), r#"{"hooks":{}}"#).unwrap();
}

#[test]
fn up_up_down_down_is_idempotent_and_preserves_unrelated_settings() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let ws = tmp.path().join("ws");
    seed_baseline_workspace(&ws);
    register_workspaces(&home, &[("ws", &ws)]);

    for _ in 0..2 {
        up(&home).expect("up");
        assert_eq!(
            std::fs::read(ws.join(".brain/hooks/pi_brain_extension.ts")).unwrap(),
            include_bytes!("../../../scripts/pi_brain_extension.ts")
        );
        assert!(
            !ws.join(".brain/hooks/opencode_brain_plugin.js").exists(),
            "OpenCode support is gone, so `up` must not install its plugin"
        );
        assert!(
            ws.join(".opencode/plugins/brain.js").exists(),
            "the OpenCode removal migration owns the released plugin"
        );
        let claude_up = std::fs::read_to_string(ws.join(".claude/settings.json")).unwrap();
        assert!(claude_up.contains("BRAIN_LIFECYCLE_DIR"));
        assert!(claude_up.contains("\"theme\": \"dark\""));
    }

    for _ in 0..2 {
        down(&home).expect("down");
        assert!(ws.join(".opencode/plugins/brain.js").exists());
        assert!(!ws.join(".brain/hooks/opencode_brain_plugin.js").exists());
        let claude_down = std::fs::read_to_string(ws.join(".claude/settings.json")).unwrap();
        assert!(!claude_down.contains("BRAIN_LIFECYCLE_DIR"));
        assert!(claude_down.contains("\"theme\": \"dark\""));
    }
}

#[test]
fn down_resumes_cleanly_from_an_interrupted_downgrade() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let ws = tmp.path().join("ws");
    seed_baseline_workspace(&ws);
    register_workspaces(&home, &[("ws", &ws)]);
    up(&home).expect("up");
    // A crash halfway through `down` leaves both plugin locations filled.
    std::fs::write(
        ws.join(".brain/hooks/opencode_brain_plugin.js"),
        include_bytes!("../assets/v0_122_100/opencode_brain_plugin.js"),
    )
    .unwrap();

    down(&home).expect("resume down from mixed state");

    assert!(ws.join(".opencode/plugins/brain.js").exists());
    assert!(!ws.join(".brain/hooks/opencode_brain_plugin.js").exists());
}

#[test]
fn edited_file_or_symlink_refuses_before_mutating_any_workspace() {
    const STOP_HOOK: &str = ".brain/hooks/agent_session_stop_hook.py";
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let ws1 = tmp.path().join("ws1");
    let ws2 = tmp.path().join("ws2");
    seed_baseline_workspace(&ws1);
    seed_baseline_workspace(&ws2);
    let untouched = std::fs::read(ws1.join(STOP_HOOK)).unwrap();
    // ws2's hook is neither the frozen baseline nor the current target.
    std::fs::write(ws2.join(STOP_HOOK), "# user customized\n").unwrap();
    register_workspaces(&home, &[("ws1", &ws1), ("ws2", &ws2)]);

    assert!(up(&home).is_err(), "modified file must refuse migration");
    assert_eq!(std::fs::read(ws1.join(STOP_HOOK)).unwrap(), untouched);

    std::fs::remove_file(ws2.join(STOP_HOOK)).unwrap();
    let outside = tmp.path().join("outside.py");
    std::fs::write(&outside, &untouched).unwrap();
    symlink(&outside, ws2.join(STOP_HOOK)).unwrap();
    assert!(up(&home).is_err(), "symlinked managed file must refuse");
    assert_eq!(std::fs::read(ws1.join(STOP_HOOK)).unwrap(), untouched);
}

#[test]
fn an_edited_released_plugin_stops_the_downgrade_before_any_workspace_changes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let ws1 = tmp.path().join("ws1");
    let ws2 = tmp.path().join("ws2");
    seed_baseline_workspace(&ws1);
    seed_baseline_workspace(&ws2);
    register_workspaces(&home, &[("ws1", &ws1), ("ws2", &ws2)]);
    std::fs::write(ws2.join(".opencode/plugins/brain.js"), "// user customized\n").unwrap();
    up(&home).expect("`up` leaves the OpenCode plugin alone");
    let migrated = std::fs::read(ws1.join(".claude/settings.json")).unwrap();

    assert!(down(&home).is_err(), "modified plugin must refuse downgrade");

    assert_eq!(
        std::fs::read(ws1.join(".claude/settings.json")).unwrap(),
        migrated
    );
}
