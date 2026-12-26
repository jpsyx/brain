use serde_json::json;

use super::*;

#[test]
fn render_hook_command_produces_exact_legacy_and_private_contracts() {
    assert_eq!(
        render_hook_command(
            HookCommandStyle::ClaudeProjectDir,
            HookLayout::Legacy,
            ManagedEvent::SessionStart,
        ),
        r#"test -z "${BRAIN_ROOT-}" || python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py""#
    );
    assert_eq!(
        render_hook_command(
            HookCommandStyle::PortableBrainRoot,
            HookLayout::Private,
            ManagedEvent::SessionStart,
        ),
        r#"test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/agent_session_start_hook.py""#
    );
    assert_eq!(
        render_hook_command(
            HookCommandStyle::ClaudeProjectDir,
            HookLayout::Private,
            ManagedEvent::PostToolUse,
        ),
        r#"test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_LIFECYCLE_DIR-${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks}/receiver_observation_bridge.py""#
    );
}

#[test]
fn find_valid_managed_hook_command_enforces_exact_shape_and_preserves_independent_groups() {
    let claude_start = render_hook_command(
        HookCommandStyle::ClaudeProjectDir,
        HookLayout::Legacy,
        ManagedEvent::SessionStart,
    );
    let claude_private = render_hook_command(
        HookCommandStyle::ClaudeProjectDir,
        HookLayout::Private,
        ManagedEvent::SessionStart,
    );

    // Valid Legacy and Private forms both pass.
    for cmd in [&claude_start, &claude_private] {
        let settings = json!({
            "hooks": {
                "SessionStart": [
                    {"hooks": [{"type": "command", "command": cmd}]},
                    {"hooks": [{"type": "command", "command": "python3 /opt/user/custom.py"}]}
                ]
            }
        });
        assert_eq!(
            find_valid_managed_hook_command(
                &settings,
                HookCommandStyle::ClaudeProjectDir,
                ManagedEvent::SessionStart,
            )
            .as_deref(),
            Some(cmd.as_str())
        );
    }

    // Matcher, async, disabled, duplicate, extra handler, wrong style, and wrong event all fail.
    let bad = [
        json!({"hooks": {"SessionStart": [{"matcher": "x", "hooks": [{"type": "command", "command": claude_start}]}]}}),
        json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "async": true, "command": claude_start}]}]}}),
        json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "enabled": false, "command": claude_start}]}]}}),
        json!({"hooks": {"SessionStart": [
            {"hooks": [{"type": "command", "command": claude_start}]},
            {"hooks": [{"type": "command", "command": claude_start}]}
        ]}}),
        json!({"hooks": {"SessionStart": [{"hooks": [
            {"type": "command", "command": claude_start},
            {"type": "command", "command": "echo extra"}
        ]}]}}),
        json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": render_hook_command(HookCommandStyle::PortableBrainRoot, HookLayout::Legacy, ManagedEvent::SessionStart)}]}]}}),
        json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": render_hook_command(HookCommandStyle::ClaudeProjectDir, HookLayout::Legacy, ManagedEvent::Stop)}]}]}}),
    ];
    for case in bad {
        assert!(
            find_valid_managed_hook_command(
                &case,
                HookCommandStyle::ClaudeProjectDir,
                ManagedEvent::SessionStart,
            )
            .is_none(),
            "expected invalid hook for {case}"
        );
    }
}

/// `family` had these next to the current hooks, so every event was registered
/// twice and Codex could not start there.
#[test]
fn repair_recognizes_the_hooks_that_guard_an_empty_brain_root() {
    let script = "agent_session_stop_hook.py";
    for (style, command) in [
        (
            HookCommandStyle::ClaudeProjectDir,
            format!(
                r#"test -z "${{BRAIN_ROOT:-}}" || python3 "${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT}}}}/.brain/hooks/{script}""#
            ),
        ),
        (
            HookCommandStyle::PortableBrainRoot,
            format!(
                r#"test -z "${{BRAIN_ROOT:-}}" || python3 "${{BRAIN_ROOT}}/.brain/hooks/{script}""#
            ),
        ),
    ] {
        assert!(repair_managed_commands(style, ManagedEvent::Stop).contains(&command));
        assert!(
            !is_canonical_command_for_event(ManagedEvent::Stop, &command),
            "it may be repaired, never launched"
        );
    }
}
