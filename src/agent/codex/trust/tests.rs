use std::path::Path;

use toml_edit::DocumentMut;

use super::{
    build_projects_trust_override, plan_scoped_hook_trust, verify_post_trust_inventory,
};
use crate::agent::codex::inventory::HookInventoryEntry;

fn brain_hook(root: &str, event: &str, script: &str, trust_status: &str) -> HookInventoryEntry {
    HookInventoryEntry {
        key: format!("{root}/.codex/hooks.json:{event}:0:0"),
        event_name: event.to_owned(),
        handler_type: "command".to_owned(),
        command: format!("test -z \"${{BRAIN_ROOT-}}\" || python3 \"${{BRAIN_ROOT}}/.brain/hooks/{script}\""),
        is_async: false,
        matcher: None,
        source_path: format!("{root}/.codex/hooks.json"),
        source: "project".to_owned(),
        enabled: true,
        current_hash: format!("sha256:hash-{event}"),
        trust_status: trust_status.to_owned(),
    }
}

fn four_brain_hooks(root: &str, trust_status: &str) -> Vec<HookInventoryEntry> {
    vec![
        brain_hook(root, "sessionStart", "agent_session_start_hook.py", trust_status),
        brain_hook(root, "userPromptSubmit", "receiver_observation_bridge.py", trust_status),
        brain_hook(root, "postToolUse", "receiver_observation_bridge.py", trust_status),
        brain_hook(root, "stop", "agent_session_stop_hook.py", trust_status),
    ]
}

#[test]
fn projects_trust_override_merges_existing_entries_handles_punctuation_and_skips_if_trusted() {
    let root = Path::new("/fixture/a.b \"quoted\" dir");
    let existing: DocumentMut = r#"
[projects."/other/ws"]
trust_level = "trusted"
custom_flag = true
"#
    .parse()
    .expect("parse existing");
    let override_str = build_projects_trust_override(
        existing.get("projects").and_then(toml_edit::Item::as_table),
        root,
    )
    .expect("build override")
    .expect("override needed");

    assert!(override_str.starts_with("projects={"));
    // Must parse cleanly as TOML and contain both projects.
    let parsed: DocumentMut = format!("{override_str}\n").parse().expect("valid toml");
    let projects = parsed["projects"].as_inline_table().expect("inline table");
    assert_eq!(
        projects["/other/ws"].as_inline_table().unwrap()["custom_flag"].as_bool(),
        Some(true)
    );
    assert_eq!(
        projects["/fixture/a.b \"quoted\" dir"]
            .as_inline_table()
            .unwrap()["trust_level"]
            .as_str(),
        Some("trusted")
    );

    // Already trusted root skips emitting an override.
    let already: DocumentMut = r#"
[projects."/fixture/a.b \"quoted\" dir"]
trust_level = "trusted"
"#
    .parse()
    .expect("parse already");
    assert_eq!(
        build_projects_trust_override(
            already.get("projects").and_then(toml_edit::Item::as_table),
            root,
        )
        .expect("already trusted"),
        None
    );
}

#[test]
fn plan_scoped_hook_trust_merges_only_four_verified_brain_hooks_and_preserves_trusted_user_hooks() {
    let root = "/fixture/ws";
    let mut hooks = four_brain_hooks(root, "untrusted");
    hooks.push(HookInventoryEntry {
        key: "/fixture/user/.codex/hooks.json:stop:0:0".to_owned(),
        event_name: "stop".to_owned(),
        handler_type: "command".to_owned(),
        command: "notify-user".to_owned(),
        is_async: false,
        matcher: None,
        source_path: "/fixture/user/.codex/hooks.json".to_owned(),
        source: "user".to_owned(),
        enabled: true,
        current_hash: "sha256:user-hash".to_owned(),
        trust_status: "trusted".to_owned(),
    });
    let override_str = plan_scoped_hook_trust(&hooks, Path::new(root), None)
        .expect("valid plan")
        .expect("hooks.state needed");
    let parsed: DocumentMut = format!("{override_str}\n").parse().expect("valid toml");
    let state = parsed["hooks"]["state"].as_inline_table().expect("inline table");
    assert_eq!(state.len(), 4);
    assert!(!state.contains_key("/fixture/user/.codex/hooks.json:stop:0:0"));
}

#[test]
fn plan_scoped_hook_trust_refuses_foreign_pending_altered_async_matched_disabled_or_extra_hooks() {
    let root = "/fixture/ws";

    // Foreign untrusted hook fails closed.
    let mut foreign = four_brain_hooks(root, "untrusted");
    foreign.push(HookInventoryEntry {
        key: format!("{root}/.codex/hooks.json:stop:1:0"),
        event_name: "stop".to_owned(),
        handler_type: "command".to_owned(),
        command: "evil.sh".to_owned(),
        is_async: false,
        matcher: None,
        source_path: format!("{root}/.codex/hooks.json"),
        source: "project".to_owned(),
        enabled: true,
        current_hash: "sha256:evil".to_owned(),
        trust_status: "untrusted".to_owned(),
    });
    assert!(plan_scoped_hook_trust(&foreign, Path::new(root), None).is_err());

    // Conditional matcher fails closed.
    let mut matched = four_brain_hooks(root, "untrusted");
    matched[0].matcher = Some("Bash".to_owned());
    assert!(plan_scoped_hook_trust(&matched, Path::new(root), None).is_err());

    // Async handler fails closed.
    let mut async_hook = four_brain_hooks(root, "untrusted");
    async_hook[0].is_async = true;
    assert!(plan_scoped_hook_trust(&async_hook, Path::new(root), None).is_err());

    // Disabled Brain hook fails closed.
    let mut disabled = four_brain_hooks(root, "untrusted");
    disabled[1].enabled = false;
    assert!(plan_scoped_hook_trust(&disabled, Path::new(root), None).is_err());

    // Altered handler command fails closed.
    let mut altered = four_brain_hooks(root, "untrusted");
    altered[2].command = "echo pwned".to_owned();
    assert!(plan_scoped_hook_trust(&altered, Path::new(root), None).is_err());

    // Wrong sourcePath fails closed.
    let mut wrong_source = four_brain_hooks(root, "untrusted");
    wrong_source[3].source_path = "/other/.codex/hooks.json".to_owned();
    assert!(plan_scoped_hook_trust(&wrong_source, Path::new(root), None).is_err());

    // Post-trust verification rejects changed hash or newly trusted foreign hook.
    let before = four_brain_hooks(root, "untrusted");
    let mut after = four_brain_hooks(root, "trusted");
    assert!(verify_post_trust_inventory(&before, &after, Path::new(root)).is_ok());
    after[0].current_hash = "sha256:changed".to_owned();
    assert!(verify_post_trust_inventory(&before, &after, Path::new(root)).is_err());
}
