//! Per-frontend JSON and lightweight Codex TOML static policy rules.

use std::path::Path;

use serde_json::{Map, Value};

use super::{
    LayerScope,
    json::{is_active_code_value, is_known_brain_hook_command},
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
    for groups in events.values() {
        let Some(group_list) = groups.as_array() else {
            collector.deny(ctx.scope, "malformed hook event list");
            return;
        };
        for group in group_list {
            let Some(handlers) = group.get("hooks").and_then(Value::as_array) else {
                collector.grant_code(
                    ctx.scope,
                    ctx.safely_excludable,
                    "unrecognized hook group shape",
                );
                continue;
            };
            for handler in handlers {
                let kind = handler.get("type").and_then(Value::as_str);
                let command = handler.get("command").and_then(Value::as_str);
                let known =
                    kind == Some("command") && command.is_some_and(is_known_brain_hook_command);
                if !known {
                    collector.grant_code(
                        ctx.scope,
                        ctx.safely_excludable,
                        "non-Brain hook configured",
                    );
                }
            }
        }
    }
}

fn inspect_opencode_object(
    collector: &mut Collector,
    ctx: JsonScanCtx<'_>,
    object: &Map<String, Value>,
) {
    if let Some(permission) = object.get("permission").and_then(Value::as_object) {
        for (name, value) in permission {
            if value.as_str() == Some("deny") {
                collector.record_restriction(ctx.scope, format!("opencode:deny:{name}"));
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

/// Lightweight static scan for Codex TOML files prior to Task 12's `toml_edit` parser.
pub(super) fn inspect_codex_toml(
    collector: &mut Collector,
    scope: LayerScope,
    bytes: &[u8],
    workspace_root: Option<&Path>,
    profile: Option<&str>,
) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        collector.deny(scope, "Codex TOML configuration is not valid UTF-8");
        return;
    };
    let mut section = String::new();
    let is_trusted_scope = matches!(scope, LayerScope::User | LayerScope::Managed);
    let profile_section = profile.map(|name| format!("profiles.{name}"));
    for raw_line in text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            header
                .trim()
                .trim_matches(['[', ']'])
                .clone_into(&mut section);
            if !is_trusted_scope && is_codex_code_section(&section) {
                collector.grant_code(
                    scope,
                    false,
                    "active untrusted code source in Codex configuration",
                );
            }
            continue;
        }
        let Some((raw_key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let value = raw_value.trim();
        let in_active_section = section.is_empty()
            || section == "features"
            || profile_section.as_deref() == Some(section.as_str())
            || section_matches_root(&section, workspace_root);
        if in_active_section
            && (key == "trust_level" || key.ends_with(".trust_level"))
            && matches!(value, "\"untrusted\"" | "'untrusted'")
        {
            collector.deny(
                scope,
                "workspace is marked untrusted in Codex configuration",
            );
        }
        if in_active_section && (key == "hooks" || key == "features.hooks") && value == "false" {
            collector.deny(scope, "Codex hooks are disabled by configuration");
        }
        if !is_trusted_scope
            && matches!(
                key,
                "mcp_servers"
                    | "plugins"
                    | "apps"
                    | "shell_snapshot"
                    | "experimental_instructions_file"
            )
            && !matches!(value, "{}" | "[]" | "false")
        {
            collector.grant_code(
                scope,
                false,
                "active untrusted code source in Codex configuration",
            );
        }
    }
}

fn is_codex_code_section(section: &str) -> bool {
    matches!(section, "mcp_servers" | "plugins" | "apps")
        || section.starts_with("mcp_servers.")
        || section.starts_with("plugins.")
        || section.starts_with("apps.")
}

fn strip_toml_comment(line: &str) -> &str {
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

fn section_matches_root(section: &str, workspace_root: Option<&Path>) -> bool {
    let Some(root) = workspace_root else {
        return false;
    };
    let Some(rest) = section.strip_prefix("projects.") else {
        return false;
    };
    let unquoted = rest.trim_matches(['"', '\'']);
    Path::new(unquoted) == root
        || std::fs::canonicalize(unquoted)
            .ok()
            .is_some_and(|canon| canon == root)
}
