//! `brain logs path`: the exact live log path, or the latest finished
//! log for the requested role, on stdout and nothing else.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use chrono::SecondsFormat;

use crate::cli::LogsArgs;
use crate::logging::ProcessRole;
use crate::logging::index::{
    ActiveSessionPointer, LogFileEntry, discover_logs, read_live_active_pointer,
    runner_active_log_path, server_active_log_path, workspace_active_logs_path,
};
use crate::logging::naming::sanitize_workspace_slug;
use crate::server::lifecycle::ServerPaths;
use crate::theme::Theme;

use super::{ResolvedWorkspace, collect_live_active_paths, resolve_workspace, themed_error};

#[derive(Debug, Clone, serde::Serialize)]
struct PathJsonEntry {
    path: PathBuf,
    live: bool,
    role: ProcessRole,
    workspace: String,
    started_at: String,
    ended_at: Option<String>,
    is_current: bool,
}

fn stamp(at: chrono::DateTime<chrono::Local>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Nanos, false)
}

struct Resolved {
    primary: PathBuf,
    entries: Vec<PathJsonEntry>,
}

/// Print the resolved log path(s) and optionally copy the current one.
pub fn run(args: &LogsArgs, workspace_selector: Option<&str>) -> Result<()> {
    let theme = Theme::active();
    let requested = args.path_role();
    let effective = requested.unwrap_or(ProcessRole::Tui);
    let workspace = resolve_workspace(workspace_selector);

    let resolved = if let Some(pointer) = live_pointer(requested, workspace.as_ref()) {
        resolved_from_pointer(&pointer, effective, workspace.as_ref())
    } else if let Some(entry) =
        fallback_entry(theme, effective, workspace.as_ref(), workspace_selector)?
    {
        eprintln!(
            "{}",
            theme.muted("No live session log found; showing the latest finished log.")
        );
        Resolved {
            primary: entry.path.clone(),
            entries: vec![PathJsonEntry {
                path: entry.path.clone(),
                live: entry.active,
                role: entry.role,
                workspace: entry.workspace.clone(),
                started_at: stamp(entry.started_at),
                ended_at: entry.ended_at.map(stamp),
                is_current: entry.active,
            }],
        }
    } else {
        return Err(themed_error(
            theme,
            "❌ No brain logs found.",
            "⚠️ Run brain so a log exists, check ~/.cache/brain/logs/, then retry brain logs path.",
        ));
    };

    print_paths(args, &resolved)?;
    if args.path_copy() {
        copy_primary(theme, &resolved.primary)?;
    }
    Ok(())
}

fn resolved_from_pointer(
    pointer: &ActiveSessionPointer,
    effective: ProcessRole,
    workspace: Option<&ResolvedWorkspace>,
) -> Resolved {
    let entries: Vec<PathJsonEntry> = if pointer.files.is_empty() {
        vec![PathJsonEntry {
            path: pointer.current_path.clone(),
            live: true,
            role: effective,
            workspace: workspace.map_or_else(|| "global".to_owned(), |ws| ws.slug.clone()),
            started_at: stamp(pointer.started_at),
            ended_at: None,
            is_current: true,
        }]
    } else {
        pointer
            .files
            .iter()
            .map(|file| PathJsonEntry {
                path: file.path.clone(),
                live: true,
                role: file.role,
                workspace: file.workspace.clone(),
                started_at: stamp(file.started_at),
                ended_at: file.ended_at.map(stamp),
                is_current: file.is_current,
            })
            .collect()
    };
    Resolved {
        primary: pointer.current_path.clone(),
        entries,
    }
}

fn live_pointer(
    requested: Option<ProcessRole>,
    workspace: Option<&ResolvedWorkspace>,
) -> Option<ActiveSessionPointer> {
    match requested {
        Some(ProcessRole::Server) => {
            read_live_active_pointer(&server_active_log_path(&ServerPaths::default()))
        }
        Some(ProcessRole::Runner) => {
            workspace.and_then(|ws| read_live_active_pointer(&runner_active_log_path(&ws.paths)))
        }
        Some(ProcessRole::Tui) | None => workspace
            .and_then(|ws| read_live_active_pointer(&workspace_active_logs_path(&ws.paths))),
        Some(_) => None,
    }
}

fn fallback_entry(
    theme: Theme,
    effective: ProcessRole,
    workspace: Option<&ResolvedWorkspace>,
    workspace_selector: Option<&str>,
) -> Result<Option<LogFileEntry>> {
    let logs_dir = crate::logging::default_logs_dir();
    let active_paths = collect_live_active_paths();
    let entries = discover_logs(&logs_dir, &active_paths).map_err(|error| {
        themed_error(
            theme,
            &format!("❌ Could not read brain logs: {error}"),
            "⚠️ Check that ~/.cache/brain/logs/ is readable, then retry brain logs path.",
        )
    })?;
    let slug_filter: Option<String> = if effective == ProcessRole::Server {
        None
    } else if let Some(workspace) = workspace {
        Some(workspace.slug.clone())
    } else {
        workspace_selector.map(sanitize_workspace_slug)
    };
    Ok(entries.into_iter().find(|entry| {
        entry.role == effective
            && slug_filter
                .as_deref()
                .is_none_or(|slug| entry.workspace == slug)
    }))
}

fn print_paths(args: &LogsArgs, resolved: &Resolved) -> Result<()> {
    if args.path_json() {
        if args.path_all() {
            println!(
                "{}",
                serde_json::to_string_pretty(&resolved.entries)
                    .context("serialize log paths as JSON")?
            );
        } else {
            let single = resolved
                .entries
                .iter()
                .find(|entry| entry.path == resolved.primary)
                .or_else(|| resolved.entries.first())
                .expect("a resolved log always carries one entry");
            println!(
                "{}",
                serde_json::to_string_pretty(single).context("serialize log path as JSON")?
            );
        }
        return Ok(());
    }
    if args.path_all() {
        for entry in &resolved.entries {
            println!("{}", entry.path.display());
        }
    } else {
        println!("{}", resolved.primary.display());
    }
    Ok(())
}

fn copy_primary(theme: Theme, primary: &std::path::Path) -> Result<()> {
    match crate::clipboard::copy_path(primary) {
        Ok(report) => {
            eprintln!(
                "{}",
                theme.success(&format!(
                    "✓ Copied {} via {}",
                    primary.display(),
                    report.detail
                ))
            );
            Ok(())
        }
        Err(error) => Err(themed_error(
            theme,
            &format!(
                "❌ Could not copy log path: {}",
                crate::logging::format_error_chain(error.as_ref())
            ),
            "⚠️ Copy the path printed above by hand, or fix clipboard access and retry brain logs path --copy.",
        )),
    }
}
