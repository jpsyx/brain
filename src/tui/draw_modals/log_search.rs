//! The Search-brain-logs modal: a live-filtering picker over every log file
//! in the logs directory, newest first.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
};

use crate::logging::index::LogFileEntry;
use crate::render::{ACCENT_CYAN, ACCENT_YELLOW, TEXT_DIM, TEXT_PRIMARY, TEXT_VERY_DIM};
use crate::tui::draw::layout::centered_rect;
use crate::tui::modal_state::LogSearchState;

const FOOTER: &str = " Enter: view  ^O: open in editor  ^Y: copy path  Esc: close";

fn format_size(size_bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    if size_bytes < KIB {
        format!("{size_bytes} B")
    } else if size_bytes < MIB {
        let tenths = size_bytes.saturating_mul(10) / KIB;
        format!("{}.{} KiB", tenths / 10, tenths % 10)
    } else {
        let tenths = size_bytes.saturating_mul(10) / MIB;
        format!("{}.{} MiB", tenths / 10, tenths % 10)
    }
}

fn row_text(entry: &LogFileEntry) -> String {
    let end = entry.ended_at.map_or_else(
        || "now".to_owned(),
        |ended| ended.format("%H:%M").to_string(),
    );
    let active = if entry.active { " [active]" } else { "" };
    format!(
        "{}  {}-{end}  {:<10} {:<16} {}{active}",
        entry.date.format("%Y-%m-%d"),
        entry.started_at.format("%H:%M"),
        entry.role.as_str(),
        entry.workspace,
        format_size(entry.size_bytes),
    )
}

pub(crate) fn draw_log_search(f: &mut Frame, state: &LogSearchState, area: Rect) {
    let modal_width = if area.width <= 4 {
        area.width
    } else {
        area.width.saturating_sub(4)
    }
    .max(1);
    let modal_height = if area.height <= 2 {
        area.height
    } else {
        area.height.saturating_sub(2)
    }
    .max(1);
    let modal = centered_rect(modal_width, modal_height, area);
    f.render_widget(Clear, modal);

    let accent = Style::default().fg(ACCENT_CYAN);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(accent)
        .title(Line::from(Span::styled(
            " Search brain logs ",
            accent.add_modifier(Modifier::BOLD),
        )));
    let inner = block.inner(modal);
    f.render_widget(block, modal);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let chunks = Layout::vertical([
        Constraint::Length(1), // query
        Constraint::Length(1), // separator
        Constraint::Min(1),    // results
        Constraint::Length(1), // highlighted path preview
        Constraint::Length(1), // feedback
        Constraint::Length(1), // footer
    ])
    .split(inner);

    let query_line = Line::from(vec![
        Span::styled(" > ", accent.add_modifier(Modifier::BOLD)),
        Span::styled(state.query().to_owned(), Style::default().fg(TEXT_PRIMARY)),
    ]);
    f.render_widget(Paragraph::new(query_line), chunks[0]);
    if chunks[0].width > 3 {
        let cursor = u16::try_from(state.query().chars().count())
            .unwrap_or(u16::MAX)
            .min(chunks[0].width.saturating_sub(4));
        f.set_cursor_position((
            chunks[0].x.saturating_add(3).saturating_add(cursor),
            chunks[0].y,
        ));
    }

    f.render_widget(
        Paragraph::new("\u{2500}".repeat(usize::from(chunks[1].width)))
            .style(Style::default().fg(TEXT_VERY_DIM)),
        chunks[1],
    );

    let filtered = state.filtered_entries();
    let selected = state.selected().min(filtered.len().saturating_sub(1));
    let visible = usize::from(chunks[2].height).max(1);
    let start = if selected >= visible {
        selected + 1 - visible
    } else {
        0
    };
    let active_style = Style::default()
        .fg(ACCENT_YELLOW)
        .add_modifier(Modifier::BOLD);
    let inactive_style = Style::default().fg(TEXT_PRIMARY);
    let lines: Vec<Line> = if filtered.is_empty() {
        vec![Line::from(Span::styled(
            if state.entries().is_empty() {
                " No log files found."
            } else {
                " No logs match the filter."
            },
            Style::default().fg(TEXT_DIM),
        ))]
    } else {
        filtered
            .iter()
            .skip(start)
            .take(visible)
            .enumerate()
            .map(|(offset, entry)| {
                let is_selected = start + offset == selected;
                let marker = if is_selected { " \u{258e} " } else { "   " };
                let style = if is_selected {
                    active_style
                } else {
                    inactive_style
                };
                Line::from(vec![
                    Span::styled(marker, style),
                    Span::styled(row_text(entry), style),
                ])
            })
            .collect()
    };
    f.render_widget(Paragraph::new(lines), chunks[2]);

    let preview = state
        .selected_path()
        .map_or_else(String::new, |path| format!(" {}", path.display()));
    f.render_widget(
        Paragraph::new(preview).style(Style::default().fg(TEXT_DIM)),
        chunks[3],
    );
    if let Some(feedback) = state.feedback() {
        f.render_widget(
            Paragraph::new(format!(" {feedback}")).style(Style::default().fg(TEXT_PRIMARY)),
            chunks[4],
        );
    }
    f.render_widget(
        Paragraph::new(FOOTER).style(Style::default().fg(TEXT_DIM)),
        chunks[5],
    );
}
