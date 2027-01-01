//! What text needs on its way to the screen, so that ratatui shows it.
//!
//! ratatui drops control characters, a tab among them, which joins the words on
//! either side. It also counts a half-width katakana sound mark twice, which
//! leaves a column that is never written. Text goes through [`text`], [`line`]
//! or [`lines`] as it becomes spans, and each drawn frame through [`restore`].
//!
//! ratatui also writes the column an emoji with U+FE0F covers without moving the
//! cursor there, which shifts the row on a terminal that draws the emoji two
//! columns wide. [`restore`] leaves the columns every wide character covers
//! unwritten, and writes them again once it goes.

use std::{borrow::Cow, num::NonZeroU16};

use ratatui::{
    buffer::{Buffer, Cell, CellDiffOption, CellWidth},
    layout::Rect,
    text::Line,
};

use crate::pty_pane::PLACEHOLDER;

/// Each mark ratatui counts twice, and the noncharacter of the same place that
/// it counts once.
const MARKS: [(char, char); 2] = [('\u{ff9e}', '\u{fdd1}'), ('\u{ff9f}', '\u{fdd2}')];

/// `text` ready to become a span: a tab becomes a space, and a half-width sound
/// mark becomes a stand-in that [`restore`] maps back.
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

/// Whether `c` is drawn only with the character before it, so the two must not
/// be cut apart. A tab has no width to ask ratatui for.
pub fn is_mark(c: char) -> bool {
    !c.is_ascii_control() && c.encode_utf8(&mut [0; 4]).cell_width() == 0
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
/// for, counts each half-width mark as the one column it takes, and leaves the
/// columns a wide character covers unwritten.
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
    let row_length = usize::from(buffer.area.width).max(1);
    for row in buffer.content.chunks_mut(row_length) {
        cover_wide_cells(row);
    }
}

/// Forces the width of each wide cell of `row` and skips the columns it covers,
/// so that the frame after it goes writes them again. A covered cell that is
/// wide covers on, as a terminal is left to draw it.
///
/// A wide cell cut by the end of the row is blanked, or forced to fit if only
/// U+FE0F makes it wide: ratatui walks the buffer as one array, and would jump
/// or overrun the start of the next row.
fn cover_wide_cells(row: &mut [Cell]) {
    let columns = row.len();
    let mut covered = 0;
    for (at, cell) in row.iter_mut().enumerate() {
        let hidden = at < covered;
        // A single byte is never wide, and may be a control ratatui rejects.
        let mut width = if cell.symbol().len() > 1 {
            usize::from(cell.cell_width())
        } else {
            1
        };
        // A cut character is blanked, except a shown emoji that only U+FE0F
        // makes wide, which may fit. A cell hidden in the last column is blanked
        // too: ratatui counts a hidden mark as two columns, and would run off
        // the frame.
        let cut = at + width > columns && (hidden || !cell.symbol().contains('\u{fe0f}'));
        if cut || (hidden && at + 1 == columns) {
            cell.set_symbol(" ").set_diff_option(CellDiffOption::None);
            width = 1;
        }
        let end = columns.min(at + width);
        if hidden {
            cell.set_diff_option(CellDiffOption::Skip);
        } else if width > 1
            && let Some(forced) = u16::try_from(end - at).ok().and_then(NonZeroU16::new)
        {
            cell.set_diff_option(CellDiffOption::ForcedWidth(forced));
        }
        covered = covered.max(end);
    }
}

/// Blanks a wide character that the last column of the agent panel cuts, as a
/// history row can after a narrowing. [`restore`] sees only the screen's rows,
/// and the panel's edge is not always theirs. An emoji that only U+FE0F makes
/// wide has one column in the emulator and is kept.
pub fn blank_cut_characters(buffer: &mut Buffer, area: Rect, screen: &vt100::Screen) {
    let Some(last) = area.width.checked_sub(1) else {
        return;
    };
    for row in 0..area.height {
        if screen.cell(row, last).is_some_and(vt100::Cell::is_wide)
            && let Some(cell) = buffer.cell_mut((area.x + last, area.y + row))
        {
            cell.set_symbol(" ");
        }
    }
}

/// Makes ratatui count U+17D8 in `area` as the two columns the agent panel's
/// emulator gave it, so the character after it is drawn. Text brain lays out
/// itself keeps ratatui's own count.
pub fn match_panel_widths(buffer: &mut Buffer, area: Rect) {
    // Of the single characters, the sound marks aside, only U+17D8 is counted
    // differently: two columns against three. An emoji that only U+FE0F makes
    // wide differs too, and keeps ratatui's two columns.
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
