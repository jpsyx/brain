//! Soft-wrapping of typed text into display rows.

use ratatui::{buffer::CellWidth, style::Style, text::Span};

use crate::screen_text;

/// Soft-wraps `text` into the display rows of a text input or list that is
/// `width` characters wide, breaking at `\n` and preferably between words.
/// Always returns at least one (possibly empty) row.
///
/// A row can run past `width` by the marks of its last letter, which would not
/// be drawn at the start of the next row. Marks that would hide a U+FE0F sign at
/// the edge are left out.
pub(crate) fn wrap_input(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows = Vec::new();
    for line in text.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        // Where the row is counted from, and where its text starts: past the
        // marks the row above took.
        let (mut start, mut shown) = (0, 0);
        loop {
            if chars.len() - start <= width {
                if shown == 0 || shown < chars.len() {
                    rows.push(chars[shown..].iter().collect());
                }
                break;
            }
            // Prefer breaking after the last space inside the window;
            // otherwise hard-break at the width boundary.
            let window_end = start + width;
            let mut end = window_end;
            for i in (start..window_end).rev() {
                if chars[i] == ' ' {
                    end = i + 1;
                    break;
                }
            }
            // Counting from `shown` reads a long run of marks only once.
            let after = end.max(shown);
            let marks = chars[after..]
                .iter()
                .take_while(|&&c| screen_text::is_mark(c));
            let next = after + marks.count();
            if next > shown {
                let row: String = chars[shown..end.max(shown)].iter().collect();
                let marked: String = chars[shown..next].iter().collect();
                // U+FE0F can make its letter too wide for the edge, and hide it.
                let fits = drawn_columns(&marked) <= width.max(drawn_columns(&row));
                rows.push(if fits { marked } else { row });
            }
            (start, shown) = (end, next);
        }
    }
    rows
}

/// The columns `row` takes, summed a grapheme at a time as the paragraph lays a
/// row out. The width of the whole string is smaller for some, lam-alef among
/// them.
fn drawn_columns(row: &str) -> usize {
    let span = Span::raw(screen_text::text(row));
    span.styled_graphemes(Style::default())
        .map(|grapheme| usize::from(grapheme.symbol.cell_width()))
        .sum()
}
