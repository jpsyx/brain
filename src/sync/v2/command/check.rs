//! `brain check` under protocol 2 (plan unit M5.2): what the next sync
//! would publish and apply, from the read-only ledger and a stat-only walk.
//! It records nothing, starts nothing and touches no remote.

use std::fmt::Write as _;

use anyhow::Result;
use brain_sync::preview::{Preview, preview};
use brain_sync::{Clock as _, SystemClock};

use crate::sync::config::SyncConfig;
use crate::sync::v2::status::{ago, count};
use crate::sync::v2::{client, config, table};
use crate::theme::Theme;
use crate::workspace::WorkspaceContext;

/// How many paths each list shows before it counts the rest.
const SHOWN: usize = 20;

/// Prints the preview of `workspace`'s next sync.
///
/// # Errors
///
/// When the engine configuration, the root or the ledger cannot be read.
pub fn run(workspace: &WorkspaceContext, sync: &SyncConfig) -> Result<()> {
    let theme = Theme::active();
    crate::logging::log("check (protocol 2)");
    eprintln!(
        "{}",
        theme.info(&format!(
            "Comparing {} with what it last synced…",
            workspace.name().as_str()
        ))
    );
    let found = preview(
        &config::engine_config(workspace, sync)?,
        &table::adapters(workspace),
    )?;
    let last_check = client::status(workspace)?.last_check_ms;
    print!(
        "{}",
        render(
            workspace.name().as_str(),
            &found,
            last_check,
            SystemClock.now_ms(),
            theme
        )
    );
    Ok(())
}

/// The preview as text.
#[must_use]
pub fn render(
    workspace: &str,
    found: &Preview,
    last_check: Option<i64>,
    now_ms: i64,
    theme: Theme,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}",
        theme.heading(&format!("What a sync of {workspace} would do"))
    );
    let _ = writeln!(
        out,
        "  {}",
        theme.muted(&format!(
            "Last checked the remote {}; what arrived since is not known yet.",
            ago(last_check, now_ms)
        ))
    );
    let sections = [
        ("Would publish", &found.publish),
        ("Would delete", &found.gone),
        ("Would apply", &found.apply),
    ];
    for (label, paths) in sections {
        let summary = if paths.is_empty() {
            theme.value("nothing")
        } else {
            theme.value(&count(paths.len() as u64, "path"))
        };
        let _ = writeln!(out, "  {} {summary}", theme.muted(&format!("{label:<14}")));
        for path in paths.iter().take(SHOWN) {
            let _ = writeln!(out, "    {}", theme.accent(path));
        }
        if paths.len() > SHOWN {
            let _ = writeln!(
                out,
                "    {}",
                theme.muted(&format!("and {} more", paths.len() - SHOWN))
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_lists_each_kind_of_change() {
        let found = Preview {
            prepared: true,
            publish: (0..22).map(|n| format!("notes/{n:02}.md")).collect(),
            gone: vec!["old.md".to_owned()],
            apply: Vec::new(),
        };
        let text = render("family", &found, Some(0), 600_000, Theme::dark(false));
        for expected in [
            "What a sync of family would do",
            "Last checked the remote 10 min ago",
            "Would publish  22 paths",
            "notes/19.md",
            "and 2 more",
            "Would delete   1 path",
            "old.md",
            "Would apply    nothing",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in\n{text}");
        }
        assert!(!text.contains("notes/20.md"), "{text}");
    }
}
