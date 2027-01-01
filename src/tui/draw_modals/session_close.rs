use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
};

use crate::render::{
    ACCENT_CYAN, ACCENT_YELLOW, SELECTED_BG, TEXT_DIM, TEXT_PRIMARY, TEXT_VERY_DIM,
};
use crate::screen_text;
use crate::tui::draw::layout::centered_rect;
use crate::tui::modal_state::SessionClosePickerState;

pub(crate) fn draw_session_close_picker(
    frame: &mut Frame,
    state: &SessionClosePickerState,
    area: Rect,
) {
    let height = u16::try_from(state.rows().len())
        .unwrap_or(u16::MAX)
        .saturating_add(5)
        .min(area.height);
    let modal = centered_rect(92.min(area.width), height, area);
    frame.render_widget(Clear, modal);
    let accent = Style::new().fg(ACCENT_CYAN);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(accent)
        .title(Line::from(Span::styled(
            " Close a brain session ",
            accent.add_modifier(Modifier::BOLD),
        )));
    let inner = block.inner(modal);
    frame.render_widget(block, modal);
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(inner);
    frame.render_widget(
        Paragraph::new(" Select a session to close").style(Style::new().fg(TEXT_DIM)),
        chunks[0],
    );
    frame.render_widget(
        Paragraph::new("─".repeat(usize::from(inner.width))).style(Style::new().fg(TEXT_VERY_DIM)),
        chunks[1],
    );
    let lines: Vec<Line<'static>> = state
        .rows()
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let selected = index == state.selected();
            let marker = if selected { " ▎ " } else { "   " };
            let selected_style = |style: Style| {
                if selected {
                    style.bg(SELECTED_BG)
                } else {
                    style
                }
            };
            let marker_style = selected_style(Style::new().fg(ACCENT_CYAN));
            let title_style = selected_style(Style::new().fg(TEXT_PRIMARY));
            let label = row
                .slot
                .map_or_else(|| row.title.clone(), |slot| format!("{slot}. {}", row.title));
            let mut spans = vec![
                Span::styled(marker, marker_style),
                Span::styled(label, title_style),
            ];
            if let Some(warning) = row.warning {
                spans.push(Span::styled(
                    format!("  {warning}"),
                    selected_style(Style::new().fg(ACCENT_YELLOW)),
                ));
            }
            Line::from(spans)
        })
        .collect();
    frame.render_widget(Paragraph::new(screen_text::lines(lines)), chunks[2]);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                " ↑↓",
                Style::new().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" navigate  ", Style::new().fg(TEXT_DIM)),
            Span::styled(
                "Enter",
                Style::new().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" close  ", Style::new().fg(TEXT_DIM)),
            Span::styled(
                "Esc",
                Style::new().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" cancel", Style::new().fg(TEXT_DIM)),
        ])),
        chunks[3],
    );
}
