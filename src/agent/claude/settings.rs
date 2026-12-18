//! Claude settings resolution and bypass-permission intent preservation.

use std::{collections::BTreeSet, path::Path};

use serde_json::{Map, Value, json};

use crate::agent::{
    AgentError, HookCommandStyle, HookLayout, ManagedEvent, render_hook_command,
};

const SECRET_OR_CODE_KEYS: [&str; 11] = [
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
    "env",
];

/// Pure bypass-acknowledgement decision, strictly separate from folder trust.
pub(crate) fn acknowledge_bypass(selected: bool, forbidden: bool) -> Result<bool, &'static str> {
    if selected && forbidden {
        return Err("bypass permission mode is forbidden by effective Claude policy");
    }
    Ok(selected)
}

/// Effective Claude settings overlay resolved without broadening permissions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedClaudeSettings {
    pub(crate) overlay: Value,
    pub(crate) setting_sources: String,
    pub(crate) skip_dangerous_prompt: bool,
}

/// Resolve Claude `--settings` (inline JSON or root-relative file) and
/// `--setting-sources` without broadening permissions or leaking secrets.
pub(crate) fn resolve_claude_settings(
    args: &[String],
    workspace_root: &Path,
    user_settings: Option<&Value>,
    managed_settings: Option<&Value>,
    hook_layout: HookLayout,
) -> Result<ResolvedClaudeSettings, AgentError> {
    let mut include_user = true;
    for raw_sources in option_values(args, "--setting-sources") {
        let mut saw_user = false;
        for part in raw_sources.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match part {
                "user" => saw_user = true,
                "project" | "local" => {}
                _ => {
                    return Err(AgentError::Frontend(
                        "Claude `--setting-sources` contains an unsupported source".to_owned(),
                    ));
                }
            }
        }
        include_user = saw_user;
    }

    let mut cli_objects = Vec::new();
    for raw_setting in option_values(args, "--settings") {
        let value = load_cli_setting(raw_setting, workspace_root)?;
        let obj = value.as_object().ok_or_else(|| {
            AgentError::Frontend("Claude `--settings` must be a JSON object".to_owned())
        })?;
        for forbidden_key in SECRET_OR_CODE_KEYS {
            if obj.get(forbidden_key).is_some() {
                return Err(AgentError::Frontend(format!(
                    "Claude `--settings` contains `{forbidden_key}`, which cannot be copied into a private overlay"
                )));
            }
        }
        cli_objects.push(value);
    }

    let mut layers: Vec<&Value> = Vec::new();
    if let Some(managed) = managed_settings {
        layers.push(managed);
    }
    if include_user && let Some(user) = user_settings {
        layers.push(user);
    }
    for cli_val in &cli_objects {
        layers.push(cli_val);
    }

    let mut deny_rules = BTreeSet::new();
    let mut ask_rules = BTreeSet::new();
    let mut bypass_forbidden = false;
    let mut default_mode_bypass = false;

    for layer in &layers {
        let Some(obj) = layer.as_object() else {
            return Err(AgentError::Frontend(
                "Claude settings layer must be a JSON object".to_owned(),
            ));
        };
        if obj.get("disableAllHooks") == Some(&Value::Bool(true)) {
            return Err(AgentError::Frontend(
                "Claude hooks are disabled by effective settings (`disableAllHooks: true`)"
                    .to_owned(),
            ));
        }
        if let Some(perms) = obj.get("permissions").and_then(Value::as_object) {
            if perms.get("disableBypassPermissionsMode").and_then(Value::as_str) == Some("disable")
            {
                bypass_forbidden = true;
            }
            if perms.get("defaultMode").and_then(Value::as_str) == Some("bypassPermissions") {
                default_mode_bypass = true;
            }
            if let Some(denies) = perms.get("deny").and_then(Value::as_array) {
                for rule in denies.iter().filter_map(Value::as_str) {
                    deny_rules.insert(rule.to_owned());
                }
            }
            if let Some(asks) = perms.get("ask").and_then(Value::as_array) {
                for rule in asks.iter().filter_map(Value::as_str) {
                    ask_rules.insert(rule.to_owned());
                }
            }
        }
    }

    let cli_bypass_flag = args.iter().any(|arg| arg == "--dangerously-skip-permissions");
    let cli_permission_mode_bypass = option_values(args, "--permission-mode")
        .into_iter()
        .any(|mode| mode == "bypassPermissions");
    let bypass_selected = cli_bypass_flag || cli_permission_mode_bypass || default_mode_bypass;
    let skip_dangerous_prompt = acknowledge_bypass(bypass_selected, bypass_forbidden)
        .map_err(|reason| AgentError::Frontend(reason.to_owned()))?;

    let mut overlay = Map::new();
    if skip_dangerous_prompt {
        overlay.insert("skipDangerousModePermissionPrompt".to_owned(), json!(true));
    }

    let mut permissions = Map::new();
    if !deny_rules.is_empty() {
        permissions.insert(
            "deny".to_owned(),
            Value::Array(deny_rules.into_iter().map(Value::String).collect()),
        );
    }
    if !ask_rules.is_empty() {
        permissions.insert(
            "ask".to_owned(),
            Value::Array(ask_rules.into_iter().map(Value::String).collect()),
        );
    }
    if bypass_forbidden {
        permissions.insert(
            "disableBypassPermissionsMode".to_owned(),
            Value::String("disable".to_owned()),
        );
    }
    if !permissions.is_empty() {
        overlay.insert("permissions".to_owned(), Value::Object(permissions));
    }

    let mut hooks = Map::new();
    for event in ManagedEvent::ALL {
        let cmd = render_hook_command(HookCommandStyle::ClaudeProjectDir, hook_layout, event);
        hooks.insert(
            event.as_str().to_owned(),
            json!([{"hooks": [{"type": "command", "command": cmd}]}]),
        );
    }
    overlay.insert("hooks".to_owned(), Value::Object(hooks));

    Ok(ResolvedClaudeSettings {
        overlay: Value::Object(overlay),
        setting_sources: if include_user {
            "user".to_owned()
        } else {
            String::new()
        },
        skip_dangerous_prompt,
    })
}

fn load_cli_setting(raw: &str, workspace_root: &Path) -> Result<Value, AgentError> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed).map_err(|_| {
            AgentError::Frontend("Claude `--settings` inline JSON is malformed".to_owned())
        });
    }
    let path = Path::new(raw);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        workspace_root.join(path)
    };
    let bytes = std::fs::read(&resolved).map_err(|_| {
        AgentError::Frontend("Claude `--settings` file cannot be read".to_owned())
    })?;
    serde_json::from_slice(&bytes).map_err(|_| {
        AgentError::Frontend("Claude `--settings` file is not valid JSON".to_owned())
    })
}

fn option_values<'a>(args: &'a [String], canonical: &str) -> Vec<&'a str> {
    let mut values = Vec::new();
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg == canonical
            && let Some(value) = args.get(index + 1)
        {
            values.push(value.as_str());
            index += 2;
            continue;
        }
        if let Some(attached) = arg
            .strip_prefix(canonical)
            .and_then(|rest| rest.strip_prefix('='))
        {
            values.push(attached);
            index += 1;
            continue;
        }
        index += 1;
    }
    values
}

#[cfg(test)]
mod tests;
