use ratatui::{Terminal, backend::TestBackend};

use super::{draw_brain_input, wrap_input};
use crate::tui::modal_state::BrainInputState;

/// A letter and the mark attached to it, which takes no column of its own.
const MARKED: &str = "\u{1703}\u{1715}";

#[test]
fn a_mark_at_the_wrap_edge_stays_up_with_its_letter() {
    assert_eq!(
        wrap_input(&format!("abc{MARKED}d"), 4),
        [format!("abc{MARKED}"), "d".to_owned()]
    );
}

/// The mark is all that is left past the edge, so no row is added for it.
#[test]
fn a_mark_ending_a_full_row_adds_no_row() {
    assert_eq!(
        wrap_input(&format!("abc{MARKED}"), 4),
        [format!("abc{MARKED}")]
    );
}

#[test]
fn an_emoji_selector_that_would_hide_its_sign_is_left_out() {
    assert_eq!(wrap_input("xxx\u{26a0}\u{fe0f}y", 4), ["xxx\u{26a0}", "y"]);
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

/// The symbols of the message input holding `buffer`, which wraps at 65.
fn message_input(buffer: String) -> Vec<String> {
    let state = BrainInputState {
        buffer,
        about_task: None,
        task_label: None,
    };
    let mut terminal = Terminal::new(TestBackend::new(80, 20)).expect("a terminal");

    terminal
        .draw(|frame| draw_brain_input(frame, &state, frame.area()))
        .expect("a frame");

    let buffer = terminal.backend().buffer();
    let cells = buffer.content.iter();
    cells.map(|cell| cell.symbol().to_owned()).collect()
}

#[test]
fn a_mark_at_the_wrap_edge_of_the_message_input_is_drawn() {
    // The mark is the 66th character.
    let drawn = message_input(format!("{}{MARKED}", "x".repeat(64)));

    assert!(drawn.iter().any(|symbol| symbol == MARKED));
}

/// A mark on the edge must not push wide characters after it past the edge.
#[test]
fn a_mark_at_the_wrap_edge_hides_no_later_letter() {
    for (edge, after) in [
        ("\u{26a0}\u{fe0f}\u{4e2d}", 61),
        ("\u{26a0}\u{fe0f}\u{1f603}", 61),
        ("e\u{301}\u{4e2d}\u{6587}", 60),
    ] {
        let text = format!("{}{edge}{}Z", "x".repeat(64), "y".repeat(after));

        assert!(
            message_input(text).iter().any(|symbol| symbol == "Z"),
            "{edge}"
        );
    }
}

/// Lam and alef are one column as a string and two as the paragraph lays them
/// out, so the selector does not fit after them.
#[test]
fn a_sign_after_lam_alef_at_the_wrap_edge_is_drawn() {
    for alef in ['\u{627}', '\u{623}', '\u{622}', '\u{625}'] {
        let text = format!("{}\u{644}{alef}\u{26a0}\u{fe0f}Z", "x".repeat(62));

        let drawn = message_input(text);

        assert!(drawn.iter().any(|symbol| symbol == "\u{26a0}"), "{alef}");
        assert!(drawn.iter().any(|symbol| symbol == "Z"), "{alef}");
    }
}

#[test]
fn an_emoji_selector_that_fits_at_the_wrap_edge_stays_attached() {
    // The accent takes no column, which leaves two for the sign.
    let text = format!("{}e\u{301}\u{26a0}\u{fe0f}Z", "x".repeat(62));

    let drawn = message_input(text);

    assert!(drawn.iter().any(|symbol| symbol == "\u{26a0}\u{fe0f}"));
}
