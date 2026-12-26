//! Per-frontend JSON and `toml_edit`-backed Codex static policy rules.

use std::path::Path;

use serde_json::{Map, Value};

use crate::agent::codex::inventory::{
    CodexTomlFacts, inspect_codex_cli_override, inspect_codex_toml_lossless,
};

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

#[derive(Clone, Copy)]
pub(super) struct CodexScanCtx<'a> {
    pub(super) scope: LayerScope,
    pub(super) raw_root: Option<&'a Path>,
    pub(super) workspace_root: Option<&'a Path>,
    pub(super) profile: Option<&'a str>,
    /// The user's own Codex configuration already trusts this workspace, so
    /// Codex loads the workspace's configuration with or without Brain.
    pub(super) user_trusts_workspace: bool,
}

/// Inspect a Codex TOML configuration layer using the lossless `toml_edit` parser.
pub(super) fn inspect_codex_toml(
    collector: &mut Collector,
    ctx: &CodexScanCtx<'_>,
    bytes: &[u8],
) {
    let is_trusted_scope = match ctx.scope {
        LayerScope::User | LayerScope::Managed => true,
        LayerScope::Project => ctx.user_trusts_workspace,
        _ => false,
    };
    match inspect_codex_toml_lossless(
        bytes,
        ctx.raw_root,
        ctx.workspace_root,
        ctx.profile,
        is_trusted_scope,
    ) {
        Ok(facts) => apply_codex_facts(collector, ctx.scope, facts),
        Err(_) => collector.deny(ctx.scope, "malformed Codex TOML configuration"),
    }
}

/// Inspect a Codex CLI `-c` / `--config` override using `toml_edit`.
pub(super) fn inspect_codex_cli_config(
    collector: &mut Collector,
    ctx: &CodexScanCtx<'_>,
    entry: &str,
) {
    match inspect_codex_cli_override(entry, ctx.raw_root, ctx.workspace_root, ctx.profile) {
        Ok(facts) => apply_codex_facts(collector, LayerScope::Cli, facts),
        Err(_) => collector.deny(LayerScope::Cli, "malformed Codex `--config` override"),
    }
}

fn apply_codex_facts(collector: &mut Collector, scope: LayerScope, facts: CodexTomlFacts) {
    for restriction in facts.restrictions {
        collector.record_restriction(scope, restriction);
    }
    if facts.distrusts_workspace {
        collector.deny(scope, "workspace is marked untrusted in Codex configuration");
    }
    if facts.disables_hooks {
        collector.deny(scope, "Codex hooks are disabled by configuration");
    }
    if facts.activates_untrusted_code {
        collector.grant_code(
            scope,
            false,
            "active untrusted code source in Codex configuration",
        );
    }
}
