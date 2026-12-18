//! Per-frontend JSON and lightweight Codex TOML static policy rules.

use std::path::Path;

use serde_json::{Map, Value};

use super::{
    LayerScope,
    json::{
        expected_brain_hook_script, is_active_code_value, is_known_brain_hook_command_for_event,
    },
    scan::{Collector, JsonScanCtx},
};

const CLAUDE_CODE_KEYS: [&str; 10] = [
    "apiKeyHelper",
    "awsAuthRefresh",
    "awsCredentialExport",
    "otelHeadersHelper",
    "statusLine",
    "fileSuggestion",
    "enableAllProjectMcpServers",
    "enabledPlugins",
    "extraKnownMarketplaces",
    "mcpServers",
];
const OPENCODE_CODE_KEYS: [&str; 6] = ["plugin", "plugins", "mcp", "tools", "command", "commands"];
const PI_CODE_KEYS: [&str; 6] = [
    "extensions",
    "packages",
    "hooks",
    "mcpServers",
    "tools",
    "commands",
];

#[derive(Clone, Copy)]
pub(super) enum JsonLayerFlavor {
    Claude,
    CodexHooks,
    OpenCode,
    Pi,
}

pub(super) fn inspect_json_object_rules(
    collector: &mut Collector,
    ctx: JsonScanCtx<'_>,
    object: &Map<String, Value>,
) {
    match ctx.flavor {
        JsonLayerFlavor::Claude => inspect_claude_object(collector, ctx, object),
        JsonLayerFlavor::CodexHooks => inspect_hooks_field(collector, ctx, object),
        JsonLayerFlavor::OpenCode => inspect_opencode_object(collector, ctx, object),
        JsonLayerFlavor::Pi => inspect_pi_object(collector, ctx, object),
    }
}

fn inspect_claude_object(
    collector: &mut Collector,
    ctx: JsonScanCtx<'_>,
    object: &Map<String, Value>,
) {
    if object.get("disableAllHooks") == Some(&Value::Bool(true)) {
        collector.record_restriction(ctx.scope, "claude:disable_all_hooks".to_owned());
        collector.deny(ctx.scope, "Claude hooks are disabled by configuration");
    }
    if object.get("allowManagedHooksOnly") == Some(&Value::Bool(true)) {
        collector.record_restriction(ctx.scope, "claude:allow_managed_hooks_only".to_owned());
        collector.deny(ctx.scope, "Claude restricts hooks to managed settings only");
    }
    if let Some(permissions) = object.get("permissions") {
        let Some(map) = permissions.as_object() else {
            collector.deny(ctx.scope, "malformed Claude permissions block");
            return;
        };
        if map
            .get("disableBypassPermissionsMode")
            .and_then(Value::as_str)
            == Some("disable")
        {
            collector.record_restriction(
                ctx.scope,
                "claude:disable_bypass_permissions_mode".to_owned(),
            );
        }
        if let Some(deny) = map.get("deny") {
            let Some(items) = deny.as_array() else {
                collector.deny(ctx.scope, "malformed Claude permissions.deny list");
                return;
            };
            for item in items {
                let Some(rule) = item.as_str() else {
                    collector.deny(ctx.scope, "malformed Claude permissions.deny entry");
                    return;
                };
                collector.record_restriction(ctx.scope, format!("claude:deny:{rule}"));
            }
        }
    }
    if matches!(ctx.scope, LayerScope::User | LayerScope::Managed) {
        return;
    }
    for key in CLAUDE_CODE_KEYS {
        if object.get(key).is_some_and(is_active_code_value) {
            collector.grant_code(
                ctx.scope,
                ctx.safely_excludable,
                "active untrusted code source in Claude settings",
            );
        }
    }
    inspect_hooks_field(collector, ctx, object);
}

fn inspect_hooks_field(
    collector: &mut Collector,
    ctx: JsonScanCtx<'_>,
    object: &Map<String, Value>,
) {
    if matches!(ctx.scope, LayerScope::User | LayerScope::Managed) {
        return;
    }
    let Some(hooks) = object.get("hooks") else {
        return;
    };
    let Some(events) = hooks.as_object() else {
        collector.deny(ctx.scope, "malformed hooks configuration");
        return;
    };
    for (event, groups) in events {
        if expected_brain_hook_script(event).is_none() {
            collector.grant_code(
                ctx.scope,
                ctx.safely_excludable,
                "unrecognized hook event configured",
            );
            continue;
        }
        let Some(group_list) = groups.as_array() else {
            collector.deny(ctx.scope, "malformed hook event list");
            return;
        };
        if group_list.len() > 1 {
            collector.grant_code(
                ctx.scope,
                ctx.safely_excludable,
                "multiple hook groups configured for a Brain lifecycle event",
            );
            continue;
        }
        for group in group_list {
            let Some(group_obj) = group.as_object() else {
                collector.deny(ctx.scope, "malformed hook group object");
                return;
            };
            let allowed_group_keys = group_obj.len() == 1
                && group_obj.get("hooks").is_some_and(Value::is_array);
            if !allowed_group_keys {
                collector.grant_code(
                    ctx.scope,
                    ctx.safely_excludable,
                    "unrecognized hook group shape",
                );
                continue;
            }
            let Some(handlers) = group_obj.get("hooks").and_then(Value::as_array) else {
                collector.grant_code(
                    ctx.scope,
                    ctx.safely_excludable,
                    "unrecognized hook group shape",
                );
                continue;
            };
            if handlers.len() > 1 {
                collector.grant_code(
                    ctx.scope,
                    ctx.safely_excludable,
                    "multiple hook handlers configured for a Brain lifecycle event",
                );
                continue;
            }
            for handler in handlers {
                if !is_valid_brain_hook_handler(event, handler) {
                    collector.grant_code(
                        ctx.scope,
                        ctx.safely_excludable,
                        "non-Brain or modified hook configured",
                    );
                }
            }
        }
    }
}

fn is_valid_brain_hook_handler(event: &str, handler: &Value) -> bool {
    let Some(obj) = handler.as_object() else {
        return false;
    };
    let kind = obj.get("type").and_then(Value::as_str);
    let command = obj.get("command").and_then(Value::as_str);
    if kind != Some("command")
        || !command.is_some_and(|cmd| is_known_brain_hook_command_for_event(event, cmd))
    {
        return false;
    }
    if obj.get("async").is_some_and(|val| val != &Value::Bool(false)) {
        return false;
    }
    if obj.get("enabled").is_some_and(|val| val != &Value::Bool(true)) {
        return false;
    }
    if obj
        .get("timeout")
        .is_some_and(|val| val.as_u64().is_none_or(|n| n == 0))
    {
        return false;
    }
    obj.keys()
        .all(|key| matches!(key.as_str(), "type" | "command" | "async" | "enabled" | "timeout"))
}

fn collect_opencode_permissions(
    collector: &mut Collector,
    scope: LayerScope,
    prefix: &str,
    map: &Map<String, Value>,
) {
    for (name, value) in map {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        match value {
            Value::String(mode) if matches!(mode.as_str(), "deny" | "ask") => {
                collector.record_restriction(scope, format!("opencode:{mode}:{path}"));
            }
            Value::Object(nested) => {
                collect_opencode_permissions(collector, scope, &path, nested);
            }
            _ => {}
        }
    }
}

fn inspect_opencode_object(
    collector: &mut Collector,
    ctx: JsonScanCtx<'_>,
    object: &Map<String, Value>,
) {
    if let Some(permission) = object.get("permission").and_then(Value::as_object) {
        collect_opencode_permissions(collector, ctx.scope, "", permission);
    }
    if let Some(agents) = object.get("agent").and_then(Value::as_object) {
        for (agent_name, agent_val) in agents {
            if let Some(perm) = agent_val.get("permission").and_then(Value::as_object) {
                collect_opencode_permissions(
                    collector,
                    ctx.scope,
                    &format!("agent.{agent_name}"),
                    perm,
                );
            }
        }
    }
    if matches!(ctx.scope, LayerScope::User | LayerScope::Managed) {
        return;
    }
    for key in OPENCODE_CODE_KEYS {
        if object.get(key).is_some_and(is_active_code_value) {
            collector.grant_code(
                ctx.scope,
                ctx.safely_excludable,
                "active untrusted code source in OpenCode configuration",
            );
        }
    }
}

fn inspect_pi_object(collector: &mut Collector, ctx: JsonScanCtx<'_>, object: &Map<String, Value>) {
    if matches!(ctx.scope, LayerScope::User | LayerScope::Managed) {
        return;
    }
    for key in PI_CODE_KEYS {
        if object.get(key).is_some_and(is_active_code_value) {
            collector.grant_code(
                ctx.scope,
                ctx.safely_excludable,
                "active untrusted code source in pi configuration",
            );
        }
    }
}

pub(super) fn normalize_toml_path(raw: &str) -> String {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for ch in raw.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => {
                escaped = true;
            }
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '.' if !in_single && !in_double => {
                parts.push(current.trim().to_owned());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    parts.push(current.trim().to_owned());
    parts.join(".")
}

pub(super) struct CodexScanCtx<'a> {
    pub(super) scope: LayerScope,
    pub(super) raw_root: Option<&'a Path>,
    pub(super) workspace_root: Option<&'a Path>,
    pub(super) profile: Option<&'a str>,
}

/// Lightweight static scan for Codex TOML files prior to Task 12's `toml_edit` parser.
pub(super) fn inspect_codex_toml(
    collector: &mut Collector,
    ctx: &CodexScanCtx<'_>,
    bytes: &[u8],
) {
    let scope = ctx.scope;
    let Ok(text) = std::str::from_utf8(bytes) else {
        collector.deny(scope, "Codex TOML configuration is not valid UTF-8");
        return;
    };
    let mut section = String::new();
    let is_trusted_scope = matches!(scope, LayerScope::User | LayerScope::Managed);
    let mut seen_sections = std::collections::BTreeSet::new();
    let mut seen_keys = std::collections::BTreeSet::new();
    let mut open_delimiters: i32 = 0;

    for raw_line in text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if open_delimiters > 0 {
            open_delimiters += delimiter_delta(line);
            if open_delimiters < 0 {
                collector.deny(scope, "malformed Codex TOML configuration");
                return;
            }
            continue;
        }
        if let Some(array_header) = line.strip_prefix("[[").and_then(|s| s.strip_suffix("]]")) {
            section = normalize_toml_path(array_header.trim());
            seen_keys.clear();
            if !is_trusted_scope && is_codex_code_section(&section) {
                collector.grant_code(
                    scope,
                    false,
                    "active untrusted code source in Codex configuration",
                );
            }
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = normalize_toml_path(header.trim());
            if !seen_sections.insert(section.clone()) {
                collector.deny(scope, "duplicate section in Codex TOML configuration");
                return;
            }
            seen_keys.clear();
            if !is_trusted_scope && is_codex_code_section(&section) {
                collector.grant_code(
                    scope,
                    false,
                    "active untrusted code source in Codex configuration",
                );
            }
            continue;
        }
        let Some((raw_key, raw_value)) = split_toml_key_value(line) else {
            collector.deny(scope, "malformed Codex TOML configuration");
            continue;
        };
        let key = normalize_toml_path(raw_key.trim());
        let value = raw_value.trim();
        if !seen_keys.insert(key.clone()) {
            collector.deny(scope, "duplicate key in Codex TOML configuration");
            continue;
        }
        let delta = delimiter_delta(value);
        if delta < 0 || (delta == 0 && !is_balanced_toml_value(value)) {
            collector.deny(scope, "malformed Codex TOML configuration");
            continue;
        }
        open_delimiters = delta;
        let full_key = if section.is_empty() {
            key
        } else {
            format!("{section}.{key}")
        };
        inspect_codex_assignment(collector, ctx, &section, &full_key, value);
    }
    if open_delimiters != 0 {
        collector.deny(scope, "unterminated delimiter in Codex TOML configuration");
    }
}

pub(super) fn inspect_codex_assignment(
    collector: &mut Collector,
    ctx: &CodexScanCtx<'_>,
    section: &str,
    full_key: &str,
    value: &str,
) {
    let scope = ctx.scope;
    let raw_root = ctx.raw_root;
    let workspace_root = ctx.workspace_root;
    let profile = ctx.profile;
    let is_trusted_scope = matches!(scope, LayerScope::User | LayerScope::Managed);
    let profile_prefix = profile.map(|name| format!("profiles.{name}"));
    let in_profile = profile_prefix.as_deref().is_some_and(|p| {
        section == p
            || section.starts_with(&format!("{p}."))
            || full_key.starts_with(&format!("{p}."))
    });
    let in_active_section = section.is_empty()
        || section == "features"
        || in_profile
        || codex_section_matches_root(section, raw_root, workspace_root);

    let effective_leaf = active_codex_leaf(
        section,
        full_key,
        profile_prefix.as_deref(),
        raw_root,
        workspace_root,
    );

    if (in_active_section || effective_leaf != full_key)
        && matches!(effective_leaf, "sandbox_mode" | "approval_policy")
    {
        collector.record_restriction(scope, format!("codex:{effective_leaf}:{value}"));
    }

    // Fail closed on inline `profiles` tables (unsupported by lightweight pre-Task-12 scanner).
    if (full_key == "profiles" || full_key.starts_with("profiles.")) && value.starts_with('{') {
        collector.deny(
            scope,
            "inline Codex profiles table requires Task 12 parser validation",
        );
        return;
    }

    // Reject multiline strings or unicode escapes in projects / trust_level forms.
    let touches_trust = full_key == "projects"
        || full_key.starts_with("projects.")
        || full_key == "trust_level"
        || full_key.ends_with(".trust_level");
    if touches_trust
        && (value.contains("\"\"\"")
            || value.contains("'''")
            || value.contains("\\u")
            || value.contains("\\U")
            || full_key.contains("\\u")
            || full_key.contains("\\U"))
    {
        collector.deny(
            scope,
            "unsupported escape or multiline string in Codex trust configuration",
        );
        return;
    }

    // Explicit distrust checks (including multiline inline `projects` fail-closed).
    if full_key == "projects" {
        if (value.starts_with('{') && !value.ends_with('}'))
            || inline_projects_distrusts_root(value, raw_root, workspace_root)
        {
            collector.deny(
                scope,
                "workspace is marked untrusted in Codex configuration",
            );
        }
    } else if full_key == "trust_level" {
        if matches!(value, "\"untrusted\"" | "'untrusted'") && in_active_section {
            collector.deny(
                scope,
                "workspace is marked untrusted in Codex configuration",
            );
        }
    } else if let Some(project_key) = full_key.strip_suffix(".trust_level") {
        if matches!(value, "\"untrusted\"" | "'untrusted'") {
            let applies = if project_key.starts_with("projects.") {
                codex_section_matches_root(project_key, raw_root, workspace_root)
            } else {
                in_active_section
            };
            if applies {
                collector.deny(
                    scope,
                    "workspace is marked untrusted in Codex configuration",
                );
            }
        }
    } else if full_key.starts_with("projects.")
        && codex_section_matches_root(full_key, raw_root, workspace_root)
        && value.starts_with('{')
        && (!value.ends_with('}') || value.contains("untrusted"))
    {
        collector.deny(
            scope,
            "workspace is marked untrusted in Codex configuration",
        );
    }

    // Disabled hooks checks (including inline features table and active profile/project overrides).
    if in_active_section && (effective_leaf == "hooks" || effective_leaf == "features.hooks") {
        if value == "false" {
            collector.deny(scope, "Codex hooks are disabled by configuration");
        }
    } else if effective_leaf == "features" && value.starts_with('{') {
        if in_active_section && inline_table_disables_hooks(value) {
            collector.deny(scope, "Codex hooks are disabled by configuration");
        }
        if !is_trusted_scope && inline_features_activates_code(value) {
            collector.grant_code(
                scope,
                false,
                "active untrusted code source in Codex configuration",
            );
        }
    }

    // Active untrusted code sources (including features.* and any profiles.<p>.* in untrusted scopes).
    let untrusted_leaf = strip_any_profile_prefix(full_key);
    if !is_trusted_scope
        && (is_codex_code_key(effective_leaf) || is_codex_code_key(untrusted_leaf))
        && !matches!(value, "{}" | "[]" | "false")
    {
        collector.grant_code(
            scope,
            false,
            "active untrusted code source in Codex configuration",
        );
    }
}

fn active_codex_leaf<'a>(
    section: &str,
    full_key: &'a str,
    profile_prefix: Option<&str>,
    raw_root: Option<&Path>,
    workspace_root: Option<&Path>,
) -> &'a str {
    if let Some(prefix) = profile_prefix
        && let Some(rest) = full_key
            .strip_prefix(prefix)
            .and_then(|s| s.strip_prefix('.'))
    {
        return rest;
    }
    if codex_section_matches_root(section, raw_root, workspace_root)
        && let Some(rest) = full_key
            .strip_prefix(section)
            .and_then(|s| s.strip_prefix('.'))
    {
        return rest;
    }
    full_key
}

fn strip_any_profile_prefix(full_key: &str) -> &str {
    if let Some(rest) = full_key.strip_prefix("profiles.")
        && let Some((_, tail)) = rest.split_once('.')
    {
        return tail;
    }
    full_key
}

fn is_codex_code_key(key: &str) -> bool {
    matches!(
        key,
        "mcp_servers"
            | "plugins"
            | "apps"
            | "shell_snapshot"
            | "experimental_instructions_file"
            | "features.shell_snapshot"
            | "features.apps"
            | "features.plugins"
    ) || key.starts_with("mcp_servers.")
        || key.starts_with("plugins.")
        || key.starts_with("apps.")
}

fn is_codex_code_section(section: &str) -> bool {
    let trimmed = if let Some(rest) = section.strip_prefix("profiles.")
        && let Some((_, tail)) = rest.split_once('.')
    {
        tail
    } else {
        section
    };
    matches!(trimmed, "mcp_servers" | "plugins" | "apps")
        || trimmed.starts_with("mcp_servers.")
        || trimmed.starts_with("plugins.")
        || trimmed.starts_with("apps.")
}

fn inline_table_disables_hooks(value: &str) -> bool {
    let Some(inner) = value.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return true;
    };
    for part in split_top_level_commas(inner) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((k, v)) = split_toml_key_value(trimmed) else {
            return true;
        };
        if normalize_toml_path(k.trim()) == "hooks" && v.trim() == "false" {
            return true;
        }
    }
    false
}

fn inline_features_activates_code(value: &str) -> bool {
    let Some(inner) = value.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return true;
    };
    for part in split_top_level_commas(inner) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((k, v)) = split_toml_key_value(trimmed) else {
            return true;
        };
        let norm = normalize_toml_path(k.trim());
        if matches!(norm.as_str(), "shell_snapshot" | "apps" | "plugins") && v.trim() != "false" {
            return true;
        }
    }
    false
}

fn inline_projects_distrusts_root(
    value: &str,
    raw_root: Option<&Path>,
    workspace_root: Option<&Path>,
) -> bool {
    if !value.contains("untrusted") {
        return false;
    }
    let Some(inner) = value.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return true;
    };
    for part in split_top_level_commas(inner) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((k, v)) = split_toml_key_value(trimmed) else {
            return true;
        };
        let candidate_raw = normalize_toml_path(k.trim());
        let candidate = candidate_raw
            .strip_suffix(".trust_level")
            .unwrap_or(&candidate_raw);
        let project_key = format!("projects.{candidate}");
        if codex_section_matches_root(&project_key, raw_root, workspace_root)
            && v.contains("untrusted")
        {
            return true;
        }
    }
    false
}

fn split_top_level_commas(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0_i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '{' | '[' if !in_single && !in_double => depth += 1,
            '}' | ']' if !in_single && !in_double => depth -= 1,
            ',' if !in_single && !in_double && depth == 0 => {
                parts.push(&text[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

pub(super) fn split_toml_key_value(line: &str) -> Option<(&str, &str)> {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '=' if !in_single && !in_double => return Some((&line[..idx], &line[idx + 1..])),
            _ => {}
        }
    }
    None
}

pub(super) fn is_balanced_toml_value(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut braces = 0_i32;
    let mut brackets = 0_i32;
    for ch in trimmed.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '{' if !in_single && !in_double => braces += 1,
            '}' if !in_single && !in_double => {
                braces -= 1;
                if braces < 0 {
                    return false;
                }
            }
            '[' if !in_single && !in_double => brackets += 1,
            ']' if !in_single && !in_double => {
                brackets -= 1;
                if brackets < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    !in_single && !in_double && !escaped && braces == 0 && brackets == 0
}

fn delimiter_delta(text: &str) -> i32 {
    let mut delta = 0_i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for ch in text.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '[' | '{' if !in_single && !in_double => delta += 1,
            ']' | '}' if !in_single && !in_double => delta -= 1,
            _ => {}
        }
    }
    delta
}

pub(super) fn strip_toml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &line[..index],
            _ => {}
        }
    }
    line
}

pub(super) fn codex_section_matches_root(
    section: &str,
    raw_root: Option<&Path>,
    workspace_root: Option<&Path>,
) -> bool {
    let Some(rest) = section.strip_prefix("projects.") else {
        return false;
    };
    let unquoted = rest.trim_matches(['"', '\'']).trim_end_matches('/');
    let canonical_entry = std::fs::canonicalize(unquoted).ok();
    [raw_root, workspace_root].into_iter().flatten().any(|root| {
        let root_trimmed = root.to_string_lossy();
        let root_norm = root_trimmed.trim_end_matches('/');
        unquoted == root_norm
            || canonical_entry
                .as_deref()
                .is_some_and(|canon| canon == root)
    })
}
