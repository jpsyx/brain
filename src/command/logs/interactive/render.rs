//! Rendering for the interactive log browser.

use super::state::{Mode, details_text};
use super::{
    Block, Borders, Color, Constraint, Layout, Line, List, ListItem, ListState, Modifier,
    Paragraph, PickerState, Span, Style, Wrap, format_size, format_time_range,
};
use crate::screen_text;

pub(super) fn draw(frame: &mut ratatui::Frame<'_>, state: &PickerState) {
    let areas = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(0),
        Constraint::Length(3),
    ])
    .split(frame.area());

    let filtered = state.filtered();
    let title = format!("Brain logs ({}/{})", filtered.len(), state.entries.len());
    let filter_line = if state.mode == Mode::Filter || !state.query.is_empty() {
        Line::from(vec![
            Span::styled("/", Style::default().fg(Color::LightCyan)),
            Span::raw(state.query.clone()),
            Span::styled(
                if state.mode == Mode::Filter { "_" } else { "" },
                Style::default().fg(Color::LightGreen),
            ),
        ])
    } else {
        Line::from("Press / to filter by date, role, workspace, filename, or pid")
    };
    frame.render_widget(
        Paragraph::new(screen_text::line(filter_line))
            .block(Block::default().borders(Borders::ALL).title(title)),
        areas[0],
    );

    if state.mode == Mode::Details {
        let text = state.selected_entry().map_or_else(
            || "No log selected.".to_owned(),
            |entry| details_text(&entry),
        );
        frame.render_widget(
            Paragraph::new(screen_text::text(text))
                .block(Block::default().borders(Borders::ALL).title("Log details"))
                .wrap(Wrap { trim: false }),
            areas[1],
        );
    } else {
        let items: Vec<ListItem<'_>> = filtered
            .iter()
            .map(|entry| {
                ListItem::new(screen_text::line(Line::from(format!(
                    "{}  {}  {:<9} {:<16} {:>9}  {}",
                    entry.date.format("%Y-%m-%d"),
                    format_time_range(entry),
                    entry.role.as_str(),
                    entry.workspace,
                    format_size(entry.size_bytes),
                    entry.path.display()
                ))))
            })
            .collect();
        let list = List::new(items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title("Date  Time Range  Role  Workspace  Size  Path"),
            )
            .highlight_style(
                Style::default()
                    .fg(Color::LightGreen)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");
        let mut list_state = ListState::default();
        if !filtered.is_empty() {
            list_state.select(Some(state.selected.min(filtered.len() - 1)));
        }
        frame.render_stateful_widget(list, areas[1], &mut list_state);
    }

    let hints = match state.mode {
        Mode::Browse => {
            "↑/↓ j/k move · g/G first/last · / filter · Enter details · c copy path · o open · q quit"
        }
        Mode::Filter => {
            "Type to filter · ↑/↓ move · Enter done · Esc done · Ctrl+U clear · Ctrl+C quit"
        }
        Mode::Details => "↑/↓ j/k move · c copy path · o open · Esc back · q quit",
    };
    let footer = state.status.as_deref().unwrap_or(hints);
    frame.render_widget(
        Paragraph::new(screen_text::text(footer)).block(Block::default().borders(Borders::ALL)),
        areas[2],
    );
    screen_text::restore(frame.buffer_mut());
}
