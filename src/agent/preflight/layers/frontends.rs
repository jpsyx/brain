//! Codex and pi static configuration-layer traversal.

use std::path::{Path, PathBuf};

use super::{
    LayerContext, LayerScope, collect_ancestors, env_value,
    option_values, resolve_cli_path,
    rules::{
        CodexScanCtx, JsonLayerFlavor, inspect_codex_cli_config, inspect_codex_toml,
    },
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
            let scan = CodexScanCtx {
                scope: LayerScope::Managed,
                raw_root: ctx.raw_root,
                workspace_root: ctx.root,
                profile,
            };
            inspect_codex_toml(collector, &scan, &bytes);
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
        let scan = CodexScanCtx {
            scope: LayerScope::User,
            raw_root: ctx.raw_root,
            workspace_root: ctx.root,
            profile,
        };
        inspect_codex_toml(collector, &scan, &bytes);
    }
    if let Some(root_dir) = ctx.root {
        for (scope, ancestor) in collect_ancestors(root_dir, ctx.home) {
            inspect_codex_dir(collector, scope, &ancestor, ctx.raw_root, ctx.root, profile);
        }
        inspect_codex_dir(
            collector,
            LayerScope::Project,
            root_dir,
            ctx.raw_root,
            ctx.root,
            profile,
        );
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
            inspect_codex_dir(
                collector,
                LayerScope::Cli,
                &resolved,
                ctx.raw_root,
                ctx.root,
                profile,
            );
        }
    }
    let cli_scan = CodexScanCtx {
        scope: LayerScope::Cli,
        raw_root: ctx.raw_root,
        workspace_root: ctx.root,
        profile,
    };
    for entry in option_values(args, "--config") {
        inspect_codex_cli_config(collector, &cli_scan, entry);
    }
}

fn inspect_codex_dir(
    collector: &mut Collector,
    scope: LayerScope,
    dir: &Path,
    raw_root: Option<&Path>,
    root: Option<&Path>,
    profile: Option<&str>,
) {
    if let Some(bytes) = collector.read_file(
        scope,
        &dir.join(".codex/config.toml"),
        MAX_LAYER_FILE_BYTES,
        false,
    ) {
        let scan = CodexScanCtx {
            scope,
            raw_root,
            workspace_root: root,
            profile,
        };
        inspect_codex_toml(collector, &scan, &bytes);
    }
    inspect_json_file(
        collector,
        json_ctx(scope, Some(dir), JsonLayerFlavor::CodexHooks, false),
        &dir.join(".codex/hooks.json"),
        false,
    );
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
