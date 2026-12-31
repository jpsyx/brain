use ratatui::{Terminal, backend::TestBackend, text::Line, widgets::Paragraph};

use super::*;

/// The symbols the backend holds after a full row and then `draw` over it: only
/// what a frame update wrote has changed.
fn updated(draw: impl FnOnce(&mut ratatui::Frame)) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(8, 1)).expect("a terminal");
    terminal
        .draw(|frame| frame.render_widget(Paragraph::new("01234567"), frame.area()))
        .expect("the first frame");
    terminal.draw(draw).expect("the second frame");
    let buffer = terminal.backend().buffer();
    (0..buffer.area.width)
        .map(|column| buffer[(column, 0)].symbol().to_owned())
        .collect()
}

fn padded(symbols: &[&str]) -> Vec<String> {
    let mut row: Vec<String> = symbols.iter().map(|&symbol| symbol.to_owned()).collect();
    row.resize(8, " ".to_owned());
    row
}

#[test]
fn a_tab_becomes_one_space_in_every_span() {
    assert_eq!(text("a\tb\t"), "a b ");
    assert_eq!(
        line(Line::from(vec!["a\t".into(), "\tb".into()])).to_string(),
        "a  b"
    );
    assert!(matches!(text("plain"), Cow::Borrowed("plain")));
}

#[test]
fn text_with_half_width_marks_is_written_whole_by_a_frame_update() {
    for (drawn, symbols) in [
        ("\u{ff76}\u{ff9e}X", ["\u{ff76}", "\u{ff9e}", "X"]),
        ("\u{ff8a}\u{ff9f}Y", ["\u{ff8a}", "\u{ff9f}", "Y"]),
    ] {
        let row = updated(|frame| {
            let paragraph = Paragraph::new(line(Line::from(drawn)));
            frame.render_widget(paragraph, frame.area());
            restore(frame.buffer_mut());
        });

        assert_eq!(row, padded(&symbols), "{drawn}");
    }
}

/// The agent panel's emulator gives each mark a cell of its own.
#[test]
fn a_cell_holding_one_half_width_mark_does_not_hide_the_next() {
    for mark in ["\u{ff9e}", "\u{ff9f}"] {
        let symbols = ["\u{ff76}", mark, "X"];
        let row = updated(|frame| {
            for (column, symbol) in (0..).zip(symbols) {
                frame.buffer_mut()[(column, 0)].set_symbol(symbol);
            }
            restore(frame.buffer_mut());
        });

        assert_eq!(row, padded(&symbols), "{mark}");
    }
}

/// The second column is the wide character's own, so nothing is written to it
/// and the backend keeps what it had there.
#[test]
fn a_panel_cell_holding_khmer_sign_beyyal_hides_one_column_only() {
    let row = updated(|frame| {
        let area = frame.area();
        frame.buffer_mut()[(0, 0)].set_symbol("\u{17d8}");
        frame.buffer_mut()[(2, 0)].set_symbol("X");
        match_panel_widths(frame.buffer_mut(), area);
    });

    assert_eq!(row, padded(&["\u{17d8}", "1", "X"]));
}
