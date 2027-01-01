use ratatui::{Terminal, backend::TestBackend};

use super::{draw_brain_input, wrap_input};
use crate::tui::modal_state::BrainInputState;

/// A letter and the mark attached to it, which takes no column of its own.
const MARKED: &str = "\u{1703}\u{1715}";

#[test]
fn a_mark_at_the_wrap_edge_moves_down_with_its_letter() {
    assert_eq!(
        wrap_input(&format!("abc{MARKED}d"), 4),
        ["abc".to_owned(), format!("{MARKED}d")]
    );
}

/// Marks take no column, so the row still fits.
#[test]
fn a_letter_with_more_marks_than_the_row_is_wide_keeps_them_all() {
    let marked = format!("a{}", "\u{301}".repeat(3));

    assert_eq!(wrap_input(&marked, 2), std::slice::from_ref(&marked));
    assert_eq!(
        wrap_input(&format!("{marked}bc"), 2),
        [marked, "bc".to_owned()]
    );
}

#[test]
fn a_mark_at_the_wrap_edge_of_the_message_input_is_drawn() {
    // The input wraps at 65 characters, so the mark is the 66th.
    let state = BrainInputState {
        buffer: format!("{}{MARKED}", "x".repeat(64)),
        about_task: None,
        task_label: None,
    };
    let mut terminal = Terminal::new(TestBackend::new(80, 20)).expect("a terminal");

    terminal
        .draw(|frame| draw_brain_input(frame, &state, frame.area()))
        .expect("a frame");

    let buffer = terminal.backend().buffer();
    assert!(buffer.content.iter().any(|cell| cell.symbol() == MARKED));
}
