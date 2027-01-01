//! The Copy-current-log-path modal: the exact file this session is writing
//! (plus any rotated or session-owned siblings), wide enough to show each
//! full path on one line whenever the terminal allows it.

use crate::screen_text;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
};

use chrono::NaiveDate;

use crate::logging::SessionLogFile;
use crate::render::{ACCENT_CYAN, ACCENT_GREEN, ACCENT_RED, ACCENT_YELLOW, TEXT_DIM, TEXT_PRIMARY};
use crate::tui::draw::layout::centered_rect;
use crate::tui::modal_state::{LogCopyStatus, LogPathModalState};

/// Horizontal room around the longest rendered line: two borders plus a
/// padding column on each side.
const HORIZONTAL_CHROME: usize = 4;

const FOOTER: &str = " Enter/c: copy  o: open  v: view  Esc: close";

/// Width that shows a line of `longest_line_width` on one line, clamped to
/// the terminal. Wrapping is left to genuinely narrow terminals only.
#[must_use]
pub(crate) fn log_path_modal_width(term_width: u16, longest_line_width: usize) -> u16 {
    if term_width == 0 {
        return 0;
    }
    let max_width = if term_width <= 2 {
        term_width
    } else {
        term_width.saturating_sub(2)
    };
    let desired = longest_line_width.saturating_add(HORIZONTAL_CHROME);
    let desired = u16::try_from(desired).unwrap_or(u16::MAX);
    desired.min(max_width).max(1)
}

fn time_range_label(file: &SessionLogFile, today: NaiveDate) -> String {
    let date_prefix = if file.started_at.date_naive() == today {
        String::new()
    } else {
        format!("{} ", file.started_at.format("%Y-%m-%d"))
    };
    let end = file.ended_at.map_or_else(
        || "now".to_owned(),
        |ended| ended.format("%H:%M:%S").to_string(),
    );
    format!(
        "{date_prefix}{} - {end}",
        file.started_at.format("%H:%M:%S")
    )
}

fn meta_line(file: &SessionLogFile, today: NaiveDate) -> String {
    format!(
        "{}  {}  {}",
        time_range_label(file, today),
        file.role.display_label(),
        file.workspace
    )
}

struct Row {
    text: String,
    style: Style,
}

fn body_rows(state: &LogPathModalState, today: NaiveDate) -> Vec<Row> {
    let status_style = match state.copy_status() {
        LogCopyStatus::Copied { .. } => Style::default().fg(ACCENT_GREEN),
        LogCopyStatus::Failed { .. } => Style::default().fg(ACCENT_RED),
    };
    let mut rows = vec![Row {
        text: format!(" {}", state.copy_status().line()),
        style: status_style,
    }];
    if let Some(feedback) = state.feedback() {
        rows.push(Row {
            text: format!(" {feedback}"),
            style: Style::default().fg(TEXT_PRIMARY),
        });
    }
    rows.push(Row {
        text: String::new(),
        style: Style::default(),
    });
    if state.files().is_empty() {
        rows.push(Row {
            text: " No log file is available for this Brain run yet.".to_owned(),
            style: Style::default().fg(TEXT_DIM),
        });
        return rows;
    }
    if state.files().len() == 1 {
        let file = &state.files()[0];
        rows.push(Row {
            text: format!(" {}", meta_line(file, today)),
            style: Style::default().fg(TEXT_DIM),
        });
        rows.push(Row {
            text: format!(" {}", file.path.display()),
            style: Style::default()
                .fg(TEXT_PRIMARY)
                .add_modifier(Modifier::BOLD),
        });
        return rows;
    }
    for (index, file) in state.files().iter().enumerate() {
        let selected = index == state.selected();
        let marker = if selected { " \u{258e} " } else { "   " };
        let badge = if file.is_current { " [current]" } else { "" };
        let header_style = if selected {
            Style::default()
                .fg(ACCENT_YELLOW)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(TEXT_PRIMARY)
        };
        rows.push(Row {
            text: format!("{marker}{}. {}{badge}", index + 1, meta_line(file, today)),
            style: header_style,
        });
        rows.push(Row {
            text: format!("    {}", file.path.display()),
            style: if selected {
                Style::default().fg(TEXT_PRIMARY)
            } else {
                Style::default().fg(TEXT_DIM)
            },
        });
    }
    rows
}

fn wrapped_row_count(rows: &[Row], inner_width: u16) -> usize {
    let width = usize::from(inner_width).max(1);
    rows.iter()
        .map(|row| {
            let length = row.text.chars().count();
            length.div_ceil(width).max(1)
        })
        .sum()
}

pub(crate) fn draw_log_path(f: &mut Frame, state: &LogPathModalState, area: Rect) {
    let today = chrono::Local::now().date_naive();
    let rows = body_rows(state, today);
    let longest = rows
        .iter()
        .map(|row| row.text.chars().count())
        .chain(std::iter::once(FOOTER.chars().count()))
        .max()
        .unwrap_or(0);
    let modal_width = log_path_modal_width(area.width, longest).min(area.width);
    let inner_width = modal_width.saturating_sub(2).max(1);
    let body_height = wrapped_row_count(&rows, inner_width);
    // Two borders, the body, and the footer line.
    let modal_height = u16::try_from(body_height.saturating_add(3))
        .unwrap_or(u16::MAX)
        .min(area.height)
        .max(1);
    let modal = centered_rect(modal_width, modal_height, area);
    f.render_widget(Clear, modal);

    let accent = Style::default().fg(ACCENT_CYAN);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(accent)
        .title(Line::from(Span::styled(
            " Current log path ",
            accent.add_modifier(Modifier::BOLD),
        )));
    let inner = block.inner(modal);
    f.render_widget(block, modal);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let chunks = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(inner);
    // Keep the highlighted file visible when the list outgrows the modal:
    // status + spacer rows, then two rows per file in multi-file mode.
    let visible = usize::from(chunks[0].height).max(1);
    let selected_row = if state.files().len() > 1 {
        let header_rows = if state.feedback().is_some() { 3 } else { 2 };
        header_rows + state.selected().saturating_mul(2)
    } else {
        0
    };
    let scroll = if selected_row >= visible {
        u16::try_from(selected_row + 1 - visible).unwrap_or(u16::MAX)
    } else {
        0
    };
    let lines: Vec<Line> = rows
        .into_iter()
        .map(|row| Line::from(Span::styled(row.text, row.style)))
        .collect();
    f.render_widget(
        Paragraph::new(screen_text::lines(lines))
            .wrap(Wrap { trim: false })
            .scroll((scroll, 0)),
        chunks[0],
    );
    f.render_widget(
        Paragraph::new(FOOTER).style(Style::default().fg(TEXT_DIM)),
        chunks[1],
    );
}
