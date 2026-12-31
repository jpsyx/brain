//! What text needs on its way to the screen, so that ratatui shows it.
//!
//! ratatui drops control characters, a tab among them, which joins the words on
//! either side. It also counts a half-width katakana sound mark twice, which
//! leaves a column that is never written. Text goes through [`text`], [`line`]
//! or [`lines`] as it becomes spans, and each drawn frame through [`restore`].

use std::{borrow::Cow, num::NonZeroU16};

use ratatui::{
    buffer::{Buffer, CellDiffOption},
    layout::Rect,
    text::Line,
};

use crate::pty_pane::PLACEHOLDER;

/// Each mark ratatui counts twice, and the noncharacter of the same place that
/// it counts once.
const MARKS: [(char, char); 2] = [('\u{ff9e}', '\u{fdd1}'), ('\u{ff9f}', '\u{fdd2}')];

/// `text` as it is drawn: a tab takes one column.
pub fn text<'a>(text: impl Into<Cow<'a, str>>) -> Cow<'a, str> {
    let text = text.into();
    if !text.chars().any(|c| drawn(c) != c) {
        return text;
    }
    text.chars().map(drawn).collect::<String>().into()
}

fn drawn(c: char) -> char {
    if c == '\t' {
        return ' ';
    }
    MARKS
        .iter()
        .find_map(|&(mark, stand_in)| (c == mark).then_some(stand_in))
        .unwrap_or(c)
}

/// [`text`] for every span of `line`.
pub fn line(mut line: Line<'_>) -> Line<'_> {
    for span in &mut line.spans {
        span.content = text(std::mem::take(&mut span.content));
    }
    line
}

/// [`line()`] for every one of `lines`.
pub fn lines(lines: Vec<Line<'_>>) -> Vec<Line<'_>> {
    lines.into_iter().map(line).collect()
}

/// Gives the frame the characters that [`text`] and the agent panel stood in
/// for, and counts each half-width mark as the one column it takes.
pub fn restore(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        if cell.symbol().chars().any(|c| original(c) != c) {
            let symbol: String = cell.symbol().chars().map(original).collect();
            cell.set_symbol(&symbol);
        }
        if cell
            .symbol()
            .starts_with(|c| MARKS.iter().any(|&(mark, _)| c == mark))
        {
            cell.set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));
        }
    }
}

/// Gives ratatui the width the agent panel's emulator gave each cell of `area`.
/// Text brain lays out itself keeps ratatui's own count.
pub fn match_panel_widths(buffer: &mut Buffer, area: Rect) {
    // U+17D8 is the one character, the sound marks aside, that the two count
    // differently: two columns against three.
    let Some(two) = NonZeroU16::new(2) else {
        return;
    };
    for position in area.positions() {
        if let Some(cell) = buffer.cell_mut(position)
            && cell.symbol().starts_with('\u{17d8}')
        {
            cell.set_diff_option(CellDiffOption::ForcedWidth(two));
        }
    }
}

fn original(c: char) -> char {
    if c == PLACEHOLDER {
        return '\u{fffd}';
    }
    MARKS
        .iter()
        .find_map(|&(mark, stand_in)| (c == stand_in).then_some(mark))
        .unwrap_or(c)
}

#[cfg(test)]
mod tests;
