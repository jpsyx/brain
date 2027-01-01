//! Resizes the emulator without leaving half of a wide character on a row.
//!
//! `vt100` drops the second column of a wide character that a narrowing cuts and
//! keeps the first. The next erase or overwrite there indexes past the row, which
//! ends the reader. Such a character is blanked before the resize.

/// [`vt100::Screen::set_size`], after blanking each character it would cut.
pub fn set_size(parser: &mut vt100::Parser, rows: u16, cols: u16) {
    let (old_rows, old_cols) = parser.screen().size();
    if cols < old_cols {
        blank_cut(parser, rows.min(old_rows), cols);
    }
    parser.screen_mut().set_size(rows, cols);
}

/// Blanks, on both screens, each character of the first `rows` rows that has only
/// its first half within `cols` columns.
fn blank_cut(live: &mut vt100::Parser, rows: u16, cols: u16) {
    // A parser of its own takes the escape sequences, so that none reaches a
    // sequence or a character the live one has half read.
    let mut editor = vt100::Parser::new(1, 1, 0);
    std::mem::swap(live.screen_mut(), editor.screen_mut());
    // `cell` reads the scrolled view, and only the live rows are resized.
    let scrollback = editor.screen().scrollback();
    editor.screen_mut().set_scrollback(0);
    // The hidden screen first, so that the one showing is the one left.
    let alternate = editor.screen().alternate_screen();
    for switch in [!alternate, alternate] {
        editor.process(if switch { b"\x1b[?47h" } else { b"\x1b[?47l" });
        blank_column(&mut editor, rows, cols);
    }
    editor.screen_mut().set_scrollback(scrollback);
    std::mem::swap(live.screen_mut(), editor.screen_mut());
}

/// [`blank_cut`] for the screen `editor` shows, leaving its cursor where it was.
fn blank_column(editor: &mut vt100::Parser, rows: u16, cols: u16) {
    let cursor = editor.screen().cursor_position();
    for row in 0..rows {
        let cut = cols
            .checked_sub(1)
            .and_then(|last| editor.screen().cell(row, last));
        if cut.is_some_and(vt100::Cell::is_wide) {
            // Erasing the second half blanks the first in its own style. `CSI d`
            // and `CSI G` ignore origin mode.
            move_to(editor, row, cols);
            editor.process(b"\x1b[X");
            move_to(editor, cursor.0, cursor.1);
        }
    }
}

fn move_to(editor: &mut vt100::Parser, row: u16, col: u16) {
    editor.process(format!("\x1b[{}d\x1b[{}G", row + 1, col + 1).as_bytes());
}

#[cfg(test)]
mod tests;
