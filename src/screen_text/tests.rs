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

/// A terminal may draw an emoji with U+FE0F one column or two wide. Writing the
/// column it covers shifts the row on the second kind, and leaving it stale
/// once the emoji goes shows old text on the first.
#[test]
fn the_column_an_emoji_covers_is_written_only_once_the_emoji_goes() {
    let mut terminal = Terminal::new(TestBackend::new(8, 1)).expect("a terminal");
    let mut draw = |text: &str| {
        terminal
            .draw(|frame| {
                frame.render_widget(Paragraph::new(text), frame.area());
                restore(frame.buffer_mut());
            })
            .expect("a frame");
        let buffer = terminal.backend().buffer();
        (0..buffer.area.width)
            .map(|column| buffer[(column, 0)].symbol().to_owned())
            .collect::<Vec<_>>()
    };

    draw("01234567");

    let emoji = "\u{26a0}\u{fe0f}";
    let shown = padded(&[emoji, "1", "X"]);
    assert_eq!(draw(&format!("{emoji}X")), shown, "the covered column");

    // The frame holds a blank there both times.
    assert_eq!(draw("a b"), padded(&["a", " ", "b"]), "the emoji gone");
}

/// ratatui's diff walks the buffer as one array, so a width reaching past the
/// end of a row would jump the start of the next one.
#[test]
fn an_emoji_in_the_last_column_leaves_the_next_row_written() {
    let mut terminal = Terminal::new(TestBackend::new(2, 2)).expect("a terminal");
    for (last, below) in [(" ", "T"), ("\u{26a0}\u{fe0f}", " ")] {
        terminal
            .draw(|frame| {
                frame.buffer_mut()[(1, 0)].set_symbol(last);
                frame.buffer_mut()[(0, 1)].set_symbol(below);
                restore(frame.buffer_mut());
            })
            .expect("a frame");
    }

    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(0, 1)].symbol(), " ");
    assert_eq!(buffer[(1, 0)].symbol(), "\u{26a0}\u{fe0f}");
}

/// A narrowing leaves history rows at their old width, so the panel can hold a
/// whole wide character in its last column.
#[test]
fn a_wide_history_character_in_the_last_column_leaves_the_next_row_written() {
    let mut parser = vt100::Parser::new(2, 9, 2);
    parser.process("\x1b[1;8H\u{4e2d}\x1b[2;1H\n".as_bytes());
    parser.screen_mut().set_size(2, 8);
    parser.screen_mut().set_scrollback(1);
    let mut terminal = Terminal::new(TestBackend::new(8, 2)).expect("a terminal");
    terminal
        .draw(|frame| frame.render_widget(Paragraph::new("\nT"), frame.area()))
        .expect("the first frame");

    terminal
        .draw(|frame| {
            let panel = tui_term::widget::PseudoTerminal::new(parser.screen());
            frame.render_widget(panel, frame.area());
            restore(frame.buffer_mut());
        })
        .expect("the second frame");

    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(7, 0)].symbol(), " ", "the cut character");
    assert_eq!(buffer[(0, 1)].symbol(), " ");
}

/// The agent panel's emulator gives such an emoji one column, so the next one
/// can sit in the column the first covers.
#[test]
fn an_emoji_covered_by_another_is_written_once_the_first_goes() {
    let emoji = "\u{26a0}\u{fe0f}";
    let mut terminal = Terminal::new(TestBackend::new(8, 1)).expect("a terminal");
    for symbols in [[emoji, emoji], [" ", emoji]] {
        terminal
            .draw(|frame| {
                for (column, symbol) in (0..).zip(symbols) {
                    frame.buffer_mut()[(column, 0)].set_symbol(symbol);
                }
                restore(frame.buffer_mut());
            })
            .expect("a frame");
    }

    assert_eq!(terminal.backend().buffer()[(1, 0)].symbol(), emoji);
}

/// The backend's symbols after old letters, then the panel's `cells`.
fn over_old_letters(cells: &[&str]) -> Vec<String> {
    updated(|frame| {
        for (column, symbol) in (0..).zip(cells) {
            frame.buffer_mut()[(column, 0)].set_symbol(symbol);
        }
        restore(frame.buffer_mut());
    })
}

/// A covered cell that is wide covers on, as a terminal is left to draw it.
#[test]
fn a_wide_character_under_another_covers_on() {
    let emoji = "\u{26a0}\u{fe0f}";

    assert_eq!(
        over_old_letters(&[emoji, emoji, emoji]),
        [emoji, "1", "2", "3", " ", " ", " ", " "]
    );
}

#[test]
fn every_column_a_wide_character_covered_is_written_once_it_goes() {
    let mut terminal = Terminal::new(TestBackend::new(8, 1)).expect("a terminal");
    for symbols in [
        ["0", "1", "2", "3"],
        ["\u{1f44d}", " ", "\u{1f3fd}", " "],
        ["h", "i", " ", " "],
    ] {
        terminal
            .draw(|frame| {
                for (column, symbol) in (0..).zip(symbols) {
                    frame.buffer_mut()[(column, 0)].set_symbol(symbol);
                }
                restore(frame.buffer_mut());
            })
            .expect("a frame");
    }

    let buffer = terminal.backend().buffer();
    let row: Vec<&str> = (0..4).map(|column| buffer[(column, 0)].symbol()).collect();
    assert_eq!(row, ["h", "i", " ", " "]);
}

/// ratatui refreshes the columns after a coloured wide cell that goes, and
/// would run off the end of the frame for one in the very last cell.
#[test]
fn a_coloured_wide_character_hidden_in_the_last_cell_can_go() {
    let emoji = "\u{26a0}\u{fe0f}";
    let red = ratatui::style::Color::Red;
    let reset = ratatui::style::Color::Reset;
    let mut terminal = Terminal::new(TestBackend::new(2, 1)).expect("a terminal");
    for cells in [[(emoji, reset), (emoji, red)], [("a", reset), ("b", reset)]] {
        terminal
            .draw(|frame| {
                for (column, (symbol, colour)) in (0..).zip(cells) {
                    frame.buffer_mut()[(column, 0)]
                        .set_symbol(symbol)
                        .set_bg(colour);
                }
                restore(frame.buffer_mut());
            })
            .expect("a frame");
    }

    assert_eq!(terminal.backend().buffer()[(1, 0)].symbol(), "b");
}

/// ratatui counts a hidden cell by its symbol, which for a half-width mark is
/// wider than the width it had, and would run off the end of the frame for one
/// in the very last cell.
#[test]
fn a_coloured_mark_hidden_at_the_end_of_the_frame_can_go() {
    let emoji = "\u{26a0}\u{fe0f}";
    let red = ratatui::style::Color::Red;
    let cases: [(&str, [&str; 2]); 4] = [
        ("\u{ff9e}", ["a", "b"]),
        ("\u{ff9f}", ["a", "b"]),
        ("\u{ff9e}", [" ", " "]),
        ("\u{ff9f}", [" ", " "]),
    ];
    let reset = ratatui::style::Color::Reset;
    for (mark, plain) in cases {
        let mut terminal = Terminal::new(TestBackend::new(2, 1)).expect("a terminal");
        for (symbols, colour) in [([emoji, mark], red), (plain, reset)] {
            terminal
                .draw(|frame| {
                    for (column, symbol) in (0..).zip(symbols) {
                        frame.buffer_mut()[(column, 0)].set_symbol(symbol);
                    }
                    frame.buffer_mut()[(1, 0)].set_bg(colour);
                    restore(frame.buffer_mut());
                })
                .expect("a frame");
        }

        let buffer = terminal.backend().buffer();
        let row = [buffer[(0, 0)].symbol(), buffer[(1, 0)].symbol()];
        assert_eq!(row, plain, "{mark}");
    }
}
