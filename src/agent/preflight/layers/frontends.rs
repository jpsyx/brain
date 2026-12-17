//! Codex, OpenCode, and pi static configuration-layer traversal.

use std::path::{Path, PathBuf};

use super::{
    LayerContext, LayerScope, collect_ancestors, env_value,
    json::is_known_brain_opencode_plugin,
    option_values, resolve_cli_path,
    rules::{JsonLayerFlavor, inspect_codex_toml},
    scan::{Collector, JsonScanCtx, MAX_LAYER_FILE_BYTES, inspect_json_file},
};

const fn json_ctx(
    scope: LayerScope,
    boundary: Option<&Path>,
    flavor: JsonLayerFlavor,
    safely_excludable: bool,
) -> JsonScanCtx<'_> {
    JsonScanCtx {
        scope,
        base_dir: None,
        boundary,
        depth: 0,
        flavor,
        safely_excludable,
    }
}

pub(super) fn inspect_codex(collector: &mut Collector, ctx: &LayerContext<'_>) {
    let args = &ctx.command.args;
    let profile = option_values(args, "--profile").into_iter().next();
    if let Some(name) = profile
        && (name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.contains("..")
            || name.chars().any(char::is_control))
    {
        collector.deny(LayerScope::Profile, "invalid Codex profile name");
    }
    for path in &ctx.managed.codex {
        if let Some(bytes) =
            collector.read_file(LayerScope::Managed, path, MAX_LAYER_FILE_BYTES, false)
        {
            inspect_codex_toml(collector, LayerScope::Managed, &bytes, ctx.root, profile);
        }
    }
    let codex_home = env_value(ctx.env, "CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| ctx.home.map(|dir| dir.join(".codex")));
    if let Some(dir) = &codex_home
        && let Some(bytes) = collector.read_file(
            LayerScope::User,
            &dir.join("config.toml"),
            MAX_LAYER_FILE_BYTES,
            false,
        )
    {
        inspect_codex_toml(collector, LayerScope::User, &bytes, ctx.root, profile);
    }
    if let Some(root_dir) = ctx.root {
        for (scope, ancestor) in collect_ancestors(root_dir, ctx.home) {
            inspect_codex_dir(collector, scope, &ancestor, ctx.root, profile);
        }
        inspect_codex_dir(collector, LayerScope::Project, root_dir, ctx.root, profile);
    }
    for disabled in option_values(args, "--disable") {
        if disabled == "hooks" {
            collector.deny(
                LayerScope::Cli,
                "Codex hooks are disabled via `--disable hooks`",
            );
        }
    }
    for enabled in option_values(args, "--enable") {
        if matches!(enabled, "shell_snapshot" | "apps" | "plugins") {
            collector.grant_code(
                LayerScope::Cli,
                false,
                "Codex `--enable` activates untrusted executable feature",
            );
        }
    }
    for raw_dir in option_values(args, "--add-dir") {
        if let Some(resolved) = resolve_cli_path(
            collector,
            raw_dir,
            ctx.root,
            "relative Codex `--add-dir` path requires a workspace root",
        ) {
            inspect_codex_dir(collector, LayerScope::Cli, &resolved, ctx.root, profile);
        }
    }
    for entry in option_values(args, "--config") {
        inspect_codex_cli_config(collector, entry, ctx.root);
    }
}

fn inspect_codex_cli_config(collector: &mut Collector, entry: &str, root: Option<&Path>) {
    let trimmed = entry.trim();
    let Some((raw_key, raw_value)) = trimmed.split_once('=') else {
        collector.deny(LayerScope::Cli, "malformed Codex `--config` override");
        return;
    };
    let key = raw_key
        .trim()
        .split('.')
        .map(|part| part.trim().trim_matches(['"', '\'']))
        .collect::<Vec<_>>()
        .join(".");
    let value = raw_value.trim();
    if (key == "hooks" || key == "features.hooks") && value == "false" {
        collector.deny(LayerScope::Cli, "Codex hooks are disabled via `--config`");
        return;
    }
    if (key == "trust_level" || key.ends_with(".trust_level"))
        && matches!(value, "\"untrusted\"" | "'untrusted'")
    {
        collector.deny(LayerScope::Cli, "Codex trust is disabled via `--config`");
        return;
    }
    if key == "projects" && value.contains("untrusted") {
        let matches_root = root.is_none_or(|r| {
            let r_str = r.to_string_lossy();
            value.contains(r_str.as_ref())
        });
        if matches_root {
            collector.deny(LayerScope::Cli, "Codex workspace is marked untrusted via `--config`");
            return;
        }
    }
    if (matches!(
        key.as_str(),
        "mcp_servers" | "plugins" | "apps" | "shell_snapshot" | "experimental_instructions_file"
    ) || key.starts_with("mcp_servers.")
        || key.starts_with("plugins.")
        || key.starts_with("apps."))
        && !matches!(value, "{}" | "[]" | "false")
    {
        collector.grant_code(
            LayerScope::Cli,
            false,
            "Codex `--config` activates untrusted code source",
        );
    }
}

fn inspect_codex_dir(
    collector: &mut Collector,
    scope: LayerScope,
    dir: &Path,
    root: Option<&Path>,
    profile: Option<&str>,
) {
    if let Some(bytes) = collector.read_file(
        scope,
        &dir.join(".codex/config.toml"),
        MAX_LAYER_FILE_BYTES,
        false,
    ) {
        inspect_codex_toml(collector, scope, &bytes, root, profile);
    }
    inspect_json_file(
        collector,
        json_ctx(scope, Some(dir), JsonLayerFlavor::CodexHooks, false),
        &dir.join(".codex/hooks.json"),
        false,
    );
}

pub(super) fn inspect_opencode(collector: &mut Collector, ctx: &LayerContext<'_>) {
    for path in &ctx.managed.opencode {
        inspect_json_file(
            collector,
            json_ctx(LayerScope::Managed, None, JsonLayerFlavor::OpenCode, false),
            path,
            false,
        );
    }
    let xdg_config = env_value(ctx.env, "XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| ctx.home.map(|home_dir| home_dir.join(".config")));
    if let Some(xdg) = xdg_config {
        inspect_json_file(
            collector,
            json_ctx(LayerScope::User, None, JsonLayerFlavor::OpenCode, false),
            &xdg.join("opencode/opencode.json"),
            false,
        );
    }
    if let Some(root_dir) = ctx.root {
        for (scope, ancestor) in collect_ancestors(root_dir, ctx.home) {
            inspect_opencode_dir(collector, scope, &ancestor, false);
        }
        inspect_opencode_dir(collector, LayerScope::Project, root_dir, true);
    }
    if let Some(inline) = env_value(ctx.env, "OPENCODE_CONFIG_CONTENT")
        && let Some(object) = collector.parse_utf8_json(LayerScope::Env, inline.as_bytes())
    {
        collector.inspect_json_object(
            json_ctx(LayerScope::Env, None, JsonLayerFlavor::OpenCode, false),
            &object,
        );
    }
    if let Some(raw_path) = env_value(ctx.env, "OPENCODE_CONFIG") {
        let path = Path::new(raw_path);
        let resolved = if path.is_absolute() {
            Some(path.to_path_buf())
        } else {
            ctx.root.map(|dir| dir.join(path))
        };
        if let Some(target) = resolved {
            inspect_json_file(
                collector,
                json_ctx(
                    LayerScope::Env,
                    target.parent(),
                    JsonLayerFlavor::OpenCode,
                    false,
                ),
                &target,
                true,
            );
        } else {
            collector.deny(
                LayerScope::Env,
                "relative OPENCODE_CONFIG requires a workspace root",
            );
        }
    }
    if let Some(raw_dir) = env_value(ctx.env, "OPENCODE_CONFIG_DIR") {
        let path = Path::new(raw_dir);
        if !path.is_absolute() {
            collector.deny(LayerScope::Env, "OPENCODE_CONFIG_DIR must be absolute");
        } else if collector.read_dir_entries(LayerScope::Env, path).is_some() {
            inspect_opencode_config_dir(collector, LayerScope::Env, path);
        }
    }
    if matches!(
        env_value(ctx.env, "OPENCODE_DISABLE_PROJECT_CONFIG"),
        Some("1" | "true")
    ) && collector.scope_has_restrictions(LayerScope::Project)
    {
        collector.deny(
            LayerScope::Env,
            "OPENCODE_DISABLE_PROJECT_CONFIG would drop project-level restrictions",
        );
    }
}

fn inspect_opencode_config_dir(collector: &mut Collector, scope: LayerScope, dir: &Path) {
    for relative in ["opencode.json", "opencode.jsonc"] {
        inspect_json_file(
            collector,
            json_ctx(scope, Some(dir), JsonLayerFlavor::OpenCode, false),
            &dir.join(relative),
            false,
        );
    }
    for subdir in ["plugins", "plugin", "tools", "command", "commands"] {
        if collector
            .read_dir_entries(scope, &dir.join(subdir))
            .is_some_and(|entries| !entries.is_empty())
        {
            collector.grant_code(
                scope,
                false,
                "untrusted OpenCode plugin, tool, or command in OPENCODE_CONFIG_DIR",
            );
        }
    }
}

fn inspect_opencode_dir(
    collector: &mut Collector,
    scope: LayerScope,
    dir: &Path,
    safely_excludable: bool,
) {
    for relative in ["opencode.json", "opencode.jsonc", ".opencode/opencode.json"] {
        inspect_json_file(
            collector,
            json_ctx(
                scope,
                Some(dir),
                JsonLayerFlavor::OpenCode,
                safely_excludable,
            ),
            &dir.join(relative),
            false,
        );
    }
    for plugin_subdir in [".opencode/plugins", ".opencode/plugin"] {
        let plugins_dir = dir.join(plugin_subdir);
        if let Some(entries) = collector.read_dir_entries(scope, &plugins_dir) {
            for entry in entries {
                let entry_path = plugins_dir.join(&entry);
                if scope == LayerScope::Project
                    && plugin_subdir == ".opencode/plugins"
                    && entry == "brain.js"
                {
                    let bytes =
                        collector.read_file(scope, &entry_path, MAX_LAYER_FILE_BYTES, true);
                    if !bytes.as_deref().is_some_and(is_known_brain_opencode_plugin) {
                        collector.deny(scope, "modified OpenCode Brain plugin in workspace");
                    }
                } else {
                    collector.grant_code(
                        scope,
                        safely_excludable,
                        "untrusted OpenCode plugin in discovered directory",
                    );
                }
            }
        }
    }
    for subdir in [".opencode/tools", ".opencode/command", ".opencode/commands"] {
        if collector
            .read_dir_entries(scope, &dir.join(subdir))
            .is_some_and(|entries| !entries.is_empty())
        {
            collector.grant_code(
                scope,
                safely_excludable,
                "untrusted OpenCode tool or command directory",
            );
        }
    }
}

pub(super) fn inspect_pi(collector: &mut Collector, ctx: &LayerContext<'_>) {
    for path in &ctx.managed.pi {
        inspect_json_file(
            collector,
            json_ctx(LayerScope::Managed, None, JsonLayerFlavor::Pi, false),
            path,
            false,
        );
    }
    let agent_dir = env_value(ctx.env, "PI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .or_else(|| ctx.home.map(|dir| dir.join(".pi/agent")));
    if let Some(dir) = &agent_dir {
        inspect_json_file(
            collector,
            json_ctx(LayerScope::User, None, JsonLayerFlavor::Pi, false),
            &dir.join("settings.json"),
            false,
        );
    }
    if let Some(root_dir) = ctx.root {
        for (scope, ancestor) in collect_ancestors(root_dir, ctx.home) {
            inspect_pi_dir(collector, scope, &ancestor, false);
        }
        inspect_pi_dir(collector, LayerScope::Project, root_dir, true);
    }
    for raw in option_values(&ctx.command.args, "--extension") {
        if let Some(resolved) = resolve_cli_path(
            collector,
            raw,
            ctx.root,
            "relative `--extension` path requires a workspace root",
        ) {
            let _ = collector.read_file(LayerScope::Cli, &resolved, MAX_LAYER_FILE_BYTES, true);
        }
    }
}

fn inspect_pi_dir(
    collector: &mut Collector,
    scope: LayerScope,
    dir: &Path,
    safely_excludable: bool,
) {
    inspect_json_file(
        collector,
        json_ctx(scope, Some(dir), JsonLayerFlavor::Pi, safely_excludable),
        &dir.join(".pi/settings.json"),
        false,
    );
    for subdir in [".pi/extensions", ".pi/packages", ".pi/hooks"] {
        if collector
            .read_dir_entries(scope, &dir.join(subdir))
            .is_some_and(|entries| !entries.is_empty())
        {
            collector.grant_code(
                scope,
                safely_excludable,
                "untrusted pi extension, package, or hook directory",
            );
        }
    }
}
