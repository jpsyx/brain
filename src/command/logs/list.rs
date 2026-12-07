//! `brain logs list` and `brain logs search`: one discovery, filter,
//! table, and JSON engine. Unfiltered runs in a terminal hand over to
//! the interactive browser instead of printing.

use std::io::IsTerminal as _;

use anyhow::{Context as _, Result};
use chrono::{Local, TimeDelta};

use crate::cli::LogsArgs;
use crate::logging::ProcessRole;
use crate::logging::index::{LogFileEntry, discover_logs, matches_query};
use crate::logging::naming::sanitize_workspace_slug;
use crate::theme::Theme;

use super::{collect_live_active_paths, resolve_workspace, themed_error};

/// Everything one list or search run was asked for.
#[derive(Debug, Clone)]
pub(crate) struct ListRequest {
    pub query: Vec<String>,
    pub role: Option<ProcessRole>,
    pub days: Option<u32>,
    pub limit: Option<usize>,
    pub json: bool,
    pub is_search: bool,
    pub workspace_selector: Option<String>,
    pub has_filter: bool,
}

impl ListRequest {
    pub fn from_args(args: &LogsArgs, workspace_selector: Option<&str>) -> Self {
        Self {
            query: args.filter_query(),
            role: args.filter_role(),
            days: args.filter_days(),
            limit: args.filter_limit(),
            json: args.filter_json(),
            is_search: args.is_search_action(),
            workspace_selector: workspace_selector.map(str::to_owned),
            has_filter: args.has_filter(),
        }
    }

    /// The unfiltered request behind bare `brain logs`.
    pub fn bare(workspace_selector: Option<&str>) -> Self {
        Self {
            query: Vec::new(),
            role: None,
            days: None,
            limit: None,
            json: false,
            is_search: false,
            workspace_selector: workspace_selector.map(str::to_owned),
            has_filter: false,
        }
    }
}

/// Run `brain logs list` or `brain logs search`.
pub fn run(args: &LogsArgs, workspace_selector: Option<&str>) -> Result<()> {
    let request = ListRequest::from_args(args, workspace_selector);
    let entries = discover_filtered(&request)?;
    let theme = Theme::active();

    if request.json {
        if entries.is_empty() {
            println!("[]");
            return Err(no_match_error(theme));
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&entries).context("serialize log list as JSON")?
        );
        return Ok(());
    }

    let filtered = request.has_filter || request.workspace_selector.is_some();
    if !filtered && super::interactive_terminal_available() {
        if entries.is_empty() {
            return Err(no_match_error(theme));
        }
        return super::interactive::run(entries, request.is_search);
    }

    if entries.is_empty() {
        return Err(no_match_error(theme));
    }
    let table_theme = if std::io::stdout().is_terminal() {
        Theme::active()
    } else {
        Theme::dark(false)
    };
    print!("{}", format_table(&entries, table_theme));
    Ok(())
}

/// The themed failure for an empty result set.
pub(crate) fn no_match_error(theme: Theme) -> anyhow::Error {
    themed_error(
        theme,
        "❌ No brain logs match.",
        "⚠️ Try fewer query words, a wider --days range, or brain logs list with no filters.",
    )
}

/// Discover every log once, then apply workspace, role, days, query-word,
/// and limit filters. Newest first, as discovery returns them.
pub(crate) fn discover_filtered(request: &ListRequest) -> Result<Vec<LogFileEntry>> {
    let theme = Theme::active();
    let logs_dir = crate::logging::default_logs_dir();
    let active_paths = collect_live_active_paths();
    let discovered = discover_logs(&logs_dir, &active_paths).map_err(|error| {
        themed_error(
            theme,
            &format!("❌ Could not read brain logs: {error}"),
            "⚠️ Check that ~/.cache/brain/logs/ is readable, then retry brain logs list.",
        )
    })?;

    let today = Local::now().date_naive();
    let workspace_slug = request.workspace_selector.as_deref().map(|selector| {
        resolve_workspace(Some(selector)).map_or_else(
            || sanitize_workspace_slug(selector),
            |workspace| workspace.slug,
        )
    });
    let words: Vec<String> = request
        .query
        .iter()
        .flat_map(|word| {
            word.split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    let cutoff = request.days.and_then(|days| {
        today.checked_sub_signed(TimeDelta::days(i64::from(days.saturating_sub(1))))
    });

    let mut entries: Vec<LogFileEntry> = discovered
        .into_iter()
        .filter(|entry| {
            workspace_slug
                .as_deref()
                .is_none_or(|slug| entry.workspace == slug)
        })
        .filter(|entry| request.role.is_none_or(|role| entry.role == role))
        .filter(|entry| cutoff.is_none_or(|cutoff| entry.date >= cutoff))
        .filter(|entry| words.is_empty() || matches_query(entry, &words, today))
        .collect();
    if let Some(limit) = request.limit {
        entries.truncate(limit);
    }
    Ok(entries)
}

/// `HH:MM-HH:MM` for a finished log, `HH:MM-now` while it is live.
#[must_use]
pub(crate) fn format_time_range(entry: &LogFileEntry) -> String {
    let end = entry.ended_at.map_or_else(
        || "now".to_owned(),
        |ended| ended.format("%H:%M").to_string(),
    );
    format!("{}-{}", entry.started_at.format("%H:%M"), end)
}

/// A short human size: bytes, then one-decimal KiB, MiB, or GiB.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub(crate) fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

fn pad_end(text: &str, width: usize) -> String {
    let mut padded = text.to_owned();
    while padded.chars().count() < width {
        padded.push(' ');
    }
    padded
}

fn pad_start(text: &str, width: usize) -> String {
    let missing = width.saturating_sub(text.chars().count());
    format!("{}{text}", " ".repeat(missing))
}

/// The clean aligned table printed on stdout: Date, Time Range, Role,
/// Workspace, Size, Path. Only the header carries color, so piped rows
/// stay plain and every column keeps its alignment.
#[must_use]
pub(crate) fn format_table(entries: &[LogFileEntry], theme: Theme) -> String {
    let headers = ["Date", "Time Range", "Role", "Workspace", "Size", "Path"];
    let rows: Vec<[String; 6]> = entries
        .iter()
        .map(|entry| {
            [
                entry.date.format("%Y-%m-%d").to_string(),
                format_time_range(entry),
                entry.role.as_str().to_owned(),
                entry.workspace.clone(),
                format_size(entry.size_bytes),
                entry.path.display().to_string(),
            ]
        })
        .collect();
    let mut widths = [0_usize; 5];
    for (index, width) in widths.iter_mut().enumerate() {
        *width = headers[index].chars().count();
        for row in &rows {
            *width = (*width).max(row[index].chars().count());
        }
    }
    let render = |cells: &[String; 6]| -> String {
        format!(
            "{}  {}  {}  {}  {}  {}",
            pad_end(&cells[0], widths[0]),
            pad_end(&cells[1], widths[1]),
            pad_end(&cells[2], widths[2]),
            pad_end(&cells[3], widths[3]),
            pad_start(&cells[4], widths[4]),
            cells[5]
        )
    };
    let header_cells: [String; 6] = headers.map(str::to_owned);
    let mut out = theme.heading(&render(&header_cells));
    out.push('\n');
    for row in &rows {
        out.push_str(&render(row));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use chrono::{Local, TimeZone as _};

    use super::*;

    fn entry() -> LogFileEntry {
        let started = Local
            .with_ymd_and_hms(2026, 12, 6, 9, 0, 0)
            .single()
            .expect("local time");
        LogFileEntry {
            path: PathBuf::from("/logs/2026-12-06T09-00-00__tui__brain__p111.log"),
            date: started.date_naive(),
            started_at: started,
            ended_at: None,
            active: true,
            role: ProcessRole::Tui,
            workspace: "brain".to_owned(),
            pid: Some(111),
            size_bytes: 1536,
        }
    }

    #[test]
    fn sizes_and_time_ranges_render_for_people() {
        assert_eq!(format_size(12), "12 B");
        assert_eq!(format_size(1536), "1.5 KiB");
        assert_eq!(format_size(2 * 1024 * 1024), "2.0 MiB");
        assert_eq!(format_time_range(&entry()), "09:00-now");
    }

    #[test]
    fn table_aligns_every_column_and_names_them_all() {
        let table = format_table(&[entry()], Theme::dark(false));
        let mut lines = table.lines();
        let header = lines.next().expect("header");
        for heading in ["Date", "Time Range", "Role", "Workspace", "Size", "Path"] {
            assert!(header.contains(heading), "{header}");
        }
        let row = lines.next().expect("row");
        assert!(row.contains("2026-12-06"), "{row}");
        assert!(row.contains("09:00-now"), "{row}");
        assert!(row.contains("tui"), "{row}");
        assert!(row.contains("1.5 KiB"), "{row}");
        assert!(row.ends_with("__p111.log"), "{row}");
    }
}
