//! Claude Code static configuration-layer traversal.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::{
    LayerContext, LayerScope, collect_ancestors, env_value, option_values, resolve_cli_path,
    rules::JsonLayerFlavor,
    scan::{Collector, JsonScanCtx, MAX_USER_STATE_BYTES, inspect_json_file},
};

const fn claude_ctx(scope: LayerScope, boundary: Option<&Path>) -> JsonScanCtx<'_> {
    JsonScanCtx {
        scope,
        base_dir: None,
        boundary,
        depth: 0,
        flavor: JsonLayerFlavor::Claude,
        safely_excludable: false,
    }
}

pub(super) fn inspect_claude(collector: &mut Collector, ctx: &LayerContext<'_>) {
    for path in &ctx.managed.claude {
        inspect_json_file(
            collector,
            claude_ctx(LayerScope::Managed, None),
            path,
            false,
        );
    }
    let explicit_config_dir = match env_value(ctx.env, "CLAUDE_CONFIG_DIR") {
        Some(raw) => {
            if !crate::agent::preflight::is_safe_absolute_dir(raw) {
                collector.deny(
                    LayerScope::Env,
                    "CLAUDE_CONFIG_DIR must be a clean absolute directory path",
                );
                None
            } else {
                Some(PathBuf::from(raw))
            }
        }
        None => None,
    };
    let config_dir = explicit_config_dir
        .clone()
        .or_else(|| ctx.home.map(|dir| dir.join(".claude")));
    if let Some(dir) = &config_dir {
        inspect_json_file(
            collector,
            claude_ctx(LayerScope::User, None),
            &dir.join("settings.json"),
            false,
        );
    }
    let trust_state_path = explicit_config_dir
        .map(|dir| dir.join(".claude.json"))
        .or_else(|| ctx.home.map(|home_dir| home_dir.join(".claude.json")));
    if let Some(path) = trust_state_path {
        inspect_trust_state(collector, &path, ctx.raw_root, ctx.root);
    }
    if let Some(root_dir) = ctx.root {
        for (scope, ancestor) in collect_ancestors(root_dir, ctx.home) {
            inspect_json_file(
                collector,
                claude_ctx(scope, Some(&ancestor)),
                &ancestor.join(".claude/settings.json"),
                false,
            );
            inspect_json_file(
                collector,
                claude_ctx(scope, Some(&ancestor)),
                &ancestor.join(".mcp.json"),
                false,
            );
        }
        inspect_json_file(
            collector,
            claude_ctx(LayerScope::Project, Some(root_dir)),
            &root_dir.join(".claude/settings.json"),
            false,
        );
        inspect_json_file(
            collector,
            claude_ctx(LayerScope::Local, Some(root_dir)),
            &root_dir.join(".claude/settings.local.json"),
            false,
        );
        inspect_json_file(
            collector,
            claude_ctx(LayerScope::Project, Some(root_dir)),
            &root_dir.join(".mcp.json"),
            false,
        );
    }
    inspect_claude_cli(collector, ctx);
}

fn inspect_trust_state(
    collector: &mut Collector,
    path: &Path,
    raw_root: Option<&Path>,
    root: Option<&Path>,
) {
    let Some(bytes) = collector.read_file(LayerScope::User, path, MAX_USER_STATE_BYTES, false)
    else {
        return;
    };
    let Some(object) = collector.parse_utf8_json(LayerScope::User, &bytes) else {
        return;
    };
    let Some(projects) = object.get("projects").and_then(Value::as_object) else {
        return;
    };
    for (project_key, entry) in projects {
        let normalized_key = project_key.trim_end_matches('/');
        let canonical_key = std::fs::canonicalize(normalized_key).ok();
        let matches = [raw_root, root].into_iter().flatten().any(|candidate| {
            let cand = candidate.to_string_lossy();
            let normalized_cand = cand.trim_end_matches('/');
            normalized_key == normalized_cand
                || canonical_key
                    .as_deref()
                    .is_some_and(|canon| canon == candidate)
        });
        if matches
            && entry
                .as_object()
                .and_then(|obj| obj.get("hasTrustDialogAccepted"))
                == Some(&Value::Bool(false))
        {
            collector.deny(
                LayerScope::User,
                "workspace is explicitly marked untrusted in Claude configuration",
            );
        }
    }
}

fn inspect_claude_cli(collector: &mut Collector, ctx: &LayerContext<'_>) {
    let args = &ctx.command.args;
    for raw in option_values(args, "--settings") {
        let trimmed = raw.trim();
        if trimmed.starts_with('{') {
            if let Some(object) = collector.parse_utf8_json(LayerScope::Cli, trimmed.as_bytes()) {
                collector.inspect_json_object(claude_ctx(LayerScope::Cli, None), &object);
            }
        } else if let Some(resolved) = resolve_cli_path(
            collector,
            raw,
            ctx.root,
            "relative `--settings` path requires a workspace root",
        ) {
            inspect_json_file(
                collector,
                claude_ctx(LayerScope::Cli, resolved.parent()),
                &resolved,
                true,
            );
        }
    }

    for raw in option_values(args, "--plugin-dir") {
        let Some(resolved) = resolve_cli_path(
            collector,
            raw,
            ctx.root,
            "relative `--plugin-dir` path requires a workspace root",
        ) else {
            continue;
        };
        if collector
            .read_dir_entries(LayerScope::Cli, &resolved)
            .is_none()
        {
            collector.deny(LayerScope::Cli, "referenced `--plugin-dir` is unavailable");
        } else {
            collector.grant_code(
                LayerScope::Cli,
                false,
                "unverified `--plugin-dir` grants executable code",
            );
        }
    }

    for raw in option_values(args, "--add-dir") {
        if let Some(resolved) = resolve_cli_path(
            collector,
            raw,
            ctx.root,
            "relative `--add-dir` path requires a workspace root",
        ) {
            for rel in [
                ".claude/settings.json",
                ".claude/settings.local.json",
                ".mcp.json",
            ] {
                inspect_json_file(
                    collector,
                    claude_ctx(LayerScope::Cli, Some(&resolved)),
                    &resolved.join(rel),
                    false,
                );
            }
        }
    }

    for raw in option_values(args, "--setting-sources") {
        let mut selected = BTreeSet::new();
        for part in raw.split(',').map(str::trim) {
            if !matches!(part, "user" | "project" | "local") || !selected.insert(part) {
                collector.deny(
                    LayerScope::Cli,
                    "unsupported or duplicate `--setting-sources` entry",
                );
                break;
            }
        }
        if !selected.contains("user") && collector.scope_has_restrictions(LayerScope::User) {
            collector.deny(
                LayerScope::Cli,
                "`--setting-sources` would drop user-level restrictions",
            );
        }
        if !selected.contains("project") && collector.scope_has_restrictions(LayerScope::Project) {
            collector.deny(
                LayerScope::Cli,
                "`--setting-sources` would drop project-level restrictions",
            );
        }
        if !selected.contains("local") && collector.scope_has_restrictions(LayerScope::Local) {
            collector.deny(
                LayerScope::Cli,
                "`--setting-sources` would drop local-level restrictions",
            );
        }
    }

    let requests_bypass = args.iter().any(|arg| {
        arg == "--dangerously-skip-permissions" || arg == "--allow-dangerously-skip-permissions"
    }) || option_values(args, "--permission-mode")
        .into_iter()
        .any(|mode| mode == "bypassPermissions");
    if requests_bypass && collector.has_restriction("claude:disable_bypass_permissions_mode") {
        collector.deny(
            LayerScope::Cli,
            "command requests permission bypass forbidden by Claude policy",
        );
    }
}
