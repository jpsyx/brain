//! Drawing the conflict review overlay, in the sync-status modal's style.

use crate::screen_text;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};

use super::model::{ConflictReview, scroll_offset};
use crate::tui::draw::layout::centered_rect;

const ACCENT: ratatui::style::Color = ratatui::style::Color::Rgb(187, 154, 247);
const DIM: ratatui::style::Color = ratatui::style::Color::Rgb(122, 134, 173);
const SELECTED_BG: ratatui::style::Color = ratatui::style::Color::Rgb(50, 56, 78);

pub(crate) fn draw(f: &mut Frame, review: &ConflictReview, area: Rect) {
    let width = 100.min(area.width);
    let height = area.height.saturating_sub(4).max(6);
    let modal = centered_rect(width, height, area);
    f.render_widget(Clear, modal);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(ACCENT))
        .title(Line::from(vec![
            Span::raw(" "),
            Span::styled(
                "Sync conflicts",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
        ]))
        .title_bottom(Line::from(Span::styled(
            review.hints(),
            Style::default().fg(DIM),
        )));
    let shown = review.lines(&chrono::Local);
    let visible = usize::from(modal.height.saturating_sub(2));
    let offset = shown
        .iter()
        .position(|line| line.selected)
        .map_or(0, |selected| scroll_offset(selected, visible));
    let lines: Vec<Line> = shown
        .into_iter()
        .map(|line| {
            if line.selected {
                Line::from(Span::styled(
                    format!("▸ {}", line.text),
                    Style::default()
                        .bg(SELECTED_BG)
                        .add_modifier(Modifier::BOLD),
                ))
            } else {
                Line::from(format!("  {}", line.text))
            }
        })
        .collect();
    let offset = u16::try_from(offset).unwrap_or(u16::MAX);
    f.render_widget(
        Paragraph::new(screen_text::lines(lines))
            .block(block)
            .scroll((offset, 0)),
        modal,
    );
}
