//! Shared exact managed lifecycle event contracts for hook rendering, repair,
//! preflight verification, and doctor health checks.

use serde_json::Value;

use super::contract::HookCommandStyle;

/// Managed lifecycle hook events owned by Brain in Claude and Codex settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ManagedEvent {
    SessionStart,
    Stop,
    UserPromptSubmit,
    PostToolUse,
}

impl ManagedEvent {
    pub(crate) const ALL: [Self; 4] = [
        Self::SessionStart,
        Self::Stop,
        Self::UserPromptSubmit,
        Self::PostToolUse,
    ];

    #[must_use]
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::Stop => "Stop",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PostToolUse => "PostToolUse",
        }
    }

    #[must_use]
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "SessionStart" => Some(Self::SessionStart),
            "Stop" => Some(Self::Stop),
            "UserPromptSubmit" => Some(Self::UserPromptSubmit),
            "PostToolUse" => Some(Self::PostToolUse),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) const fn script_name(self) -> &'static str {
        match self {
            Self::SessionStart => "agent_session_start_hook.py",
            Self::Stop => "agent_session_stop_hook.py",
            Self::UserPromptSubmit | Self::PostToolUse => "receiver_observation_bridge.py",
        }
    }

    #[must_use]
    pub(crate) const fn relative_script_path(self) -> &'static str {
        match self {
            Self::SessionStart => ".brain/hooks/agent_session_start_hook.py",
            Self::Stop => ".brain/hooks/agent_session_stop_hook.py",
            Self::UserPromptSubmit | Self::PostToolUse => {
                ".brain/hooks/receiver_observation_bridge.py"
            }
        }
    }

    #[must_use]
    pub(crate) const fn legacy_script_names(self) -> &'static [&'static str] {
        match self {
            Self::SessionStart => &["claude_session_start_hook.py"],
            Self::Stop => &["claude_stop_hook.py", "agent_turn_complete_hook.py"],
            Self::UserPromptSubmit | Self::PostToolUse => &[],
        }
    }
}

/// Command path layout for Brain's managed hook entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookLayout {
    /// Pre-M1 workspace-anchored layout (`${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks` or `${BRAIN_ROOT}/.brain/hooks`).
    Legacy,
    /// M1 private per-launch layout (`${BRAIN_LIFECYCLE_DIR-<legacy-base>}`).
    Private,
}

/// Render the exact canonical Brain hook command for `(style, layout, event)`.
///
/// The `test -z "${BRAIN_ROOT-}" ||` guard keeps the hook inert in direct
/// non-Brain frontend sessions.
#[must_use]
pub(crate) fn render_hook_command(
    style: HookCommandStyle,
    layout: HookLayout,
    event: ManagedEvent,
) -> String {
    let script = event.script_name();
    match (style, layout) {
        (HookCommandStyle::ClaudeProjectDir, HookLayout::Legacy) => format!(
            r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT}}}}/.brain/hooks/{script}""#
        ),
        (HookCommandStyle::PortableBrainRoot, HookLayout::Legacy) => {
            format!(r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_ROOT}}/.brain/hooks/{script}""#)
        }
        (HookCommandStyle::ClaudeProjectDir, HookLayout::Private) => format!(
            r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_LIFECYCLE_DIR-${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT}}}}/.brain/hooks}}/{script}""#
        ),
        (HookCommandStyle::PortableBrainRoot, HookLayout::Private) => format!(
            r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_LIFECYCLE_DIR-${{BRAIN_ROOT}}/.brain/hooks}}/{script}""#
        ),
    }
}

/// Exact canonical managed commands accepted for `(style, event)` across
/// legacy and private M1 layouts.
#[must_use]
pub(crate) fn canonical_hook_commands(style: HookCommandStyle, event: ManagedEvent) -> [String; 2] {
    [
        render_hook_command(style, HookLayout::Legacy, event),
        render_hook_command(style, HookLayout::Private, event),
    ]
}

/// Exact historical Brain hook templates recognized for repair/replacement only.
#[must_use]
pub(crate) fn repair_managed_commands(style: HookCommandStyle, event: ManagedEvent) -> Vec<String> {
    let script = event.script_name();
    let rel = event.relative_script_path();
    let mut commands = vec![
        render_hook_command(style, HookLayout::Legacy, event),
        render_hook_command(style, HookLayout::Private, event),
        // Also recognize alternate Private form with `:-` fallback for repair.
        match style {
            HookCommandStyle::ClaudeProjectDir => format!(
                r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_LIFECYCLE_DIR:-${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT}}}}/.brain/hooks}}/{script}""#
            ),
            HookCommandStyle::PortableBrainRoot => format!(
                r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_LIFECYCLE_DIR:-${{BRAIN_ROOT}}/.brain/hooks}}/{script}""#
            ),
        },
        // The Legacy form with a guard that also treats an empty root as unset.
        render_hook_command(style, HookLayout::Legacy, event)
            .replacen("${BRAIN_ROOT-}", "${BRAIN_ROOT:-}", 1),
        unguarded_workspace_hook_command(style, rel),
        format!("python3 {rel}"),
    ];
    for legacy in event.legacy_script_names() {
        commands.push(legacy_hook_command(style, legacy));
        commands.push(format!("python3 .claude/brain-hooks/{legacy}"));
        if let Some(historical) = historical_home_command(legacy) {
            commands.push(historical.to_owned());
        }
    }
    commands
}

/// Whether `command` matches any exact canonical Brain command for `event`
/// across either supported frontend style (used by style-agnostic JSON preflight).
#[must_use]
pub(crate) fn is_canonical_command_for_event(event: ManagedEvent, command: &str) -> bool {
    let script = event.script_name();
    let candidates = [
        render_hook_command(HookCommandStyle::ClaudeProjectDir, HookLayout::Legacy, event),
        render_hook_command(HookCommandStyle::PortableBrainRoot, HookLayout::Legacy, event),
        render_hook_command(HookCommandStyle::ClaudeProjectDir, HookLayout::Private, event),
        render_hook_command(HookCommandStyle::PortableBrainRoot, HookLayout::Private, event),
        format!(
            r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_LIFECYCLE_DIR:-${{BRAIN_ROOT}}/.brain/hooks}}/{script}""#
        ),
        format!(r#"python3 "${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT}}}}/.brain/hooks/{script}""#),
        format!(r#"python3 "${{BRAIN_ROOT}}/.brain/hooks/{script}""#),
    ];
    candidates.iter().any(|candidate| candidate == command)
}

fn is_any_managed_or_historical_command(command: &str) -> bool {
    for style in [
        HookCommandStyle::ClaudeProjectDir,
        HookCommandStyle::PortableBrainRoot,
    ] {
        for event in ManagedEvent::ALL {
            if repair_managed_commands(style, event)
                .iter()
                .any(|known| known == command)
            {
                return true;
            }
        }
    }
    false
}

/// Return the matched command if `group` is a single-handler canonical Brain
/// hook group for `(style, event)` with exact shape (no matcher, no extra
/// handlers, `type == "command"`, not async, not disabled, valid optional timeout).
#[must_use]
pub(crate) fn match_exact_managed_group(
    group: &Value,
    style: HookCommandStyle,
    event: ManagedEvent,
) -> Option<&str> {
    let group_obj = group.as_object()?;
    if group_obj.len() != 1 {
        return None;
    }
    let handlers = group_obj.get("hooks")?.as_array()?;
    if handlers.len() != 1 {
        return None;
    }
    let handler = handlers[0].as_object()?;
    if handler.get("type").and_then(Value::as_str) != Some("command") {
        return None;
    }
    if handler.get("async").is_some_and(|v| v != &Value::Bool(false)) {
        return None;
    }
    if handler.get("enabled").is_some_and(|v| v != &Value::Bool(true)) {
        return None;
    }
    if handler
        .get("timeout")
        .is_some_and(|v| v.as_u64().is_none_or(|n| n == 0))
    {
        return None;
    }
    if !handler
        .keys()
        .all(|k| matches!(k.as_str(), "type" | "command" | "async" | "enabled" | "timeout"))
    {
        return None;
    }
    let command = handler.get("command").and_then(Value::as_str)?;
    let allowed = canonical_hook_commands(style, event);
    allowed
        .iter()
        .any(|candidate| candidate == command)
        .then_some(command)
}

/// Validate `settings["hooks"][event]` against Brain's exact managed contract.
///
/// Returns `Some(command)` iff there is exactly one exact canonical Brain hook
/// group for `(style, event)` and no stale, modified, duplicate, or cross-event
/// Brain hook entries in that event list. Independently authorized separate
/// non-Brain groups are preserved.
#[must_use]
pub(crate) fn find_valid_managed_hook_command(
    settings: &Value,
    style: HookCommandStyle,
    event: ManagedEvent,
) -> Option<String> {
    let entries = settings
        .get("hooks")
        .and_then(|hooks| hooks.get(event.as_str()))
        .and_then(Value::as_array)?;
    let mut matched: Option<String> = None;
    for group in entries {
        if let Some(cmd) = match_exact_managed_group(group, style, event) {
            if matched.is_some() {
                return None;
            }
            matched = Some(cmd.to_owned());
            continue;
        }
        // Any non-matching group must not contain a managed or historical Brain hook
        // (prevents modified matchers, async/disabled flags, extra handlers, wrong style,
        // or wrong event script from sneaking past health checks).
        if let Some(handlers) = group.get("hooks").and_then(Value::as_array) {
            for handler in handlers {
                if let Some(cmd) = handler.get("command").and_then(Value::as_str)
                    && is_any_managed_or_historical_command(cmd)
                {
                    return None;
                }
            }
        }
    }
    matched
}

/// Whether `list` already contains the single exact target command with no
/// stale managed entries (used by `hooks::replace_entry` for idempotence).
#[must_use]
pub(crate) fn has_exact_managed_hook_for_install(
    list: &[Value],
    style: HookCommandStyle,
    event: ManagedEvent,
    target_command: &str,
    managed_commands: &[String],
) -> bool {
    let mut canonical_count = 0_usize;
    for group in list {
        if let Some(cmd) = match_exact_managed_group(group, style, event)
            && cmd == target_command
        {
            canonical_count += 1;
            continue;
        }
        if let Some(handlers) = group.get("hooks").and_then(Value::as_array) {
            for handler in handlers {
                if let Some(cmd) = handler.get("command").and_then(Value::as_str)
                    && managed_commands.iter().any(|managed| managed == cmd)
                {
                    return false;
                }
            }
        }
    }
    canonical_count == 1
}

fn historical_home_command(script: &str) -> Option<&'static str> {
    match script {
        "claude_session_start_hook.py" => {
            Some("python3 ~/brain/.claude/brain-hooks/claude_session_start_hook.py")
        }
        "claude_stop_hook.py" => Some("python3 ~/brain/.claude/brain-hooks/claude_stop_hook.py"),
        _ => None,
    }
}

fn legacy_hook_command(style: HookCommandStyle, script: &str) -> String {
    match style {
        HookCommandStyle::ClaudeProjectDir => format!(
            r#"python3 "${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT:-$HOME/brain}}}}/.claude/brain-hooks/{script}""#
        ),
        HookCommandStyle::PortableBrainRoot => {
            format!(r#"python3 "${{BRAIN_ROOT:-$HOME/brain}}/.claude/brain-hooks/{script}""#)
        }
    }
}

fn unguarded_workspace_hook_command(style: HookCommandStyle, relative_path: &str) -> String {
    match style {
        HookCommandStyle::ClaudeProjectDir => {
            format!(r#"python3 "${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT}}}}/{relative_path}""#)
        }
        HookCommandStyle::PortableBrainRoot => {
            format!(r#"python3 "${{BRAIN_ROOT}}/{relative_path}""#)
        }
    }
}

#[cfg(test)]
mod tests;
