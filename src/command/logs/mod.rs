//! `brain logs`: exact live paths, history listing and search, the
//! interactive browser, and the backwards-compatible open/copy forms.

use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::cli::LogsArgs;
use crate::logging::naming::sanitize_workspace_slug;
use crate::theme::Theme;
use crate::workspace::{MachineRegistry, RegistryStore, WorkspacePaths};

pub mod interactive;
pub mod list;
pub mod path;

/// Route one `brain logs` invocation. The global workspace selector is
/// resolved read-only here and below, never through workspace bootstrap,
/// so logs stay reachable when a workspace is broken.
pub fn run(args: &LogsArgs, workspace_selector: Option<&str>) -> Result<()> {
    match args.action_name() {
        Some("path") => path::run(args, workspace_selector),
        Some("list" | "search") => list::run(args, workspace_selector),
        Some("open") => {
            let file = args
                .open_file()
                .expect("the open subcommand always carries its file")
                .clone();
            run_open_file(&file, args.open_copy())
        }
        _ => run_legacy_or_bare(args, workspace_selector),
    }
}

fn run_legacy_or_bare(args: &LogsArgs, workspace_selector: Option<&str>) -> Result<()> {
    if let Some(file) = &args.file {
        return run_open_file(file, args.copy);
    }
    let theme = Theme::active();
    if args.copy {
        return Err(themed_error(
            theme,
            "❌ No log file was given to copy from.",
            "⚠️ Run brain logs <FILE> --copy, brain logs open <FILE> --copy, or brain logs path --copy.",
        ));
    }
    if interactive_terminal_available() {
        let entries = list::discover_filtered(&list::ListRequest::bare(workspace_selector))?;
        if entries.is_empty() {
            return Err(list::no_match_error(theme));
        }
        return interactive::run(entries, false);
    }
    Err(themed_error(
        theme,
        "❌ brain logs needs a terminal, a file, or a subcommand.",
        "⚠️ Run brain logs list, brain logs search <words>, brain logs path, or brain logs <FILE> [--copy].",
    ))
}

/// Open a complete run log or copy its recent diagnostic context. This is
/// the original `brain logs <FILE> [--copy]` behavior, unchanged.
pub(crate) fn run_open_file(path: &Path, copy: bool) -> Result<()> {
    let theme = Theme::active();
    eprintln!(
        "{}",
        theme.info(if copy {
            "Reading recent brain logs..."
        } else {
            "Opening brain log file..."
        })
    );
    let result = if copy {
        crate::logging::export::recent_logs(path)
            .and_then(|text| crate::open_target::copy_text_to_clipboard(&text))
    } else {
        crate::open_target::open_text_file(path)
    };
    if let Err(error) = result {
        crate::logging::log(format!("log export failed: {error:#}"));
        anyhow::bail!(
            "{}\n  {}",
            theme.error("❌ Could not export the brain log."),
            theme.warning(
                "⚠️ Check the file path and text editor or clipboard availability, then retry."
            )
        );
    }
    eprintln!(
        "{}",
        theme.success(if copy {
            "✓ Recent brain logs copied to clipboard"
        } else {
            "✓ Opened brain log file"
        })
    );
    Ok(())
}

/// One workspace resolved read-only for log pointer and slug lookups.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedWorkspace {
    pub slug: String,
    pub paths: WorkspacePaths,
}

pub(crate) fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from)
}

fn load_registry() -> Option<MachineRegistry> {
    let store = RegistryStore::real();
    RegistryStore::load_readable(store.path()).ok()
}

/// Resolve the selected (or default) workspace, tolerating a missing or
/// unreadable registry and unknown selectors by returning `None`.
pub(crate) fn resolve_workspace(selector: Option<&str>) -> Option<ResolvedWorkspace> {
    let registry = load_registry()?;
    let selected = registry.select(selector).ok()?;
    let name = selected.canonical_name().as_str().to_owned();
    let id = selected.record().workspace_id;
    Some(ResolvedWorkspace {
        slug: sanitize_workspace_slug(&name),
        paths: WorkspacePaths::new(&home_dir(), id),
    })
}

pub(crate) use crate::logging::index::collect_live_active_paths;

/// True on a human interactive terminal where the browser may open:
/// stdout and stderr are terminals, `NO_COLOR` is unset, `TERM` is not dumb.
#[must_use]
pub(crate) fn interactive_terminal_available() -> bool {
    std::io::stdout().is_terminal()
        && std::io::stderr().is_terminal()
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var("TERM").ok().as_deref() != Some("dumb")
}

/// The shared themed failure shape: a red line, then indented recovery.
pub(crate) fn themed_error(theme: Theme, message: &str, hint: &str) -> anyhow::Error {
    anyhow::anyhow!("{}\n  {}", theme.error(message), theme.warning(hint))
}
