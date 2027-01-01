use super::*;

/// An emulator of 5 rows by 80 columns that has read `bytes`.
fn parser(bytes: &str) -> vt100::Parser {
    let mut parser = vt100::Parser::new(5, 80, 20);
    parser.process(bytes.as_bytes());
    parser
}

fn narrow(parser: &mut vt100::Parser) {
    set_size(parser, 5, 79);
}

fn contents(parser: &vt100::Parser, row: u16, col: u16) -> &str {
    parser.screen().cell(row, col).expect("a cell").contents()
}

/// Erases to the end of the line, overwrites, deletes and erases a character.
const EDITS: [&str; 4] = ["\x1b[K", "x", "\x1b[P", "\x1b[X"];

/// Edits column 79 of the first row and asserts that later output shows.
fn assert_editable(mut parser: vt100::Parser, edit: &str) {
    parser.process(format!("\x1b[1;79H{edit}\rok").as_bytes());

    let shown = parser.screen().contents();
    assert!(shown.starts_with("ok"), "{edit:?}: {shown:?}");
}

#[test]
fn a_wide_character_cut_by_a_narrowing_leaves_the_row_editable() {
    // Each puts a wide character across columns 79 and 80.
    for drawn in [
        "\x1b[1;79H\u{2630}",
        "\x1b[1;79H\u{1fae9}",
        "\x1b[1;77H\u{ff76}\u{ff9e}\u{4e2d}",
        "\x1b[1;79H\u{4e2d}",
    ] {
        for edit in EDITS {
            let mut parser = parser(drawn);

            narrow(&mut parser);

            assert_editable(parser, edit);
        }
    }
}

#[test]
fn a_cut_on_the_main_screen_behind_a_full_screen_program_is_blanked() {
    for edit in EDITS {
        let mut parser = parser("\x1b[1;79H\u{4e2d}\x1b[?1049h");

        narrow(&mut parser);
        assert!(parser.screen().alternate_screen());
        parser.process(b"\x1b[?1049l");

        assert_eq!(contents(&parser, 0, 78), "", "{edit:?}");
        assert_editable(parser, edit);
    }
}

#[test]
fn a_cut_on_a_hidden_alternate_screen_is_blanked() {
    for edit in EDITS {
        let mut parser = parser("\x1b[?47h\x1b[1;79H\u{4e2d}\x1b[?47l");

        narrow(&mut parser);
        assert!(!parser.screen().alternate_screen());
        parser.process(b"\x1b[?47h");

        assert_eq!(contents(&parser, 0, 78), "", "{edit:?}");
        assert_editable(parser, edit);
    }
}

#[test]
fn a_wide_character_that_fits_another_row_stays_and_can_be_overwritten() {
    let mut parser = parser("\x1b[1;79H\u{2630}\x1b[2;78H\u{4e2d}");

    narrow(&mut parser);
    assert_eq!(contents(&parser, 1, 77), "\u{4e2d}");
    parser.process(b"\x1b[2;79HX");

    assert_eq!(contents(&parser, 1, 78), "X");
    assert_eq!(contents(&parser, 1, 77), "");
}

#[test]
fn a_full_row_keeps_its_last_character_and_the_cursor_stays_at_the_edge() {
    let full = "a".repeat(79);
    let mut parser = parser(&format!("\x1b[1;79H\u{2630}\x1b[3;1H{full}"));

    narrow(&mut parser);

    assert_eq!(parser.screen().contents(), format!("\n\n{full}"));
    assert_eq!(parser.screen().cursor_position(), (2, 78));
}

#[test]
fn a_scrolled_back_screen_keeps_its_offset() {
    let mut parser = parser("1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\x1b[1;79H\u{2630}");
    parser.screen_mut().set_scrollback(2);

    narrow(&mut parser);

    assert_eq!(parser.screen().scrollback(), 2);
    parser.screen_mut().set_scrollback(0);
    assert_editable(parser, "\x1b[K");
}

#[test]
fn an_escape_sequence_split_by_a_narrowing_still_applies() {
    let mut parser = parser("\x1b[1;79H\u{2630}\x1b[2;1H\x1b[3");

    narrow(&mut parser);
    parser.process(b"1mX");

    let cell = parser.screen().cell(1, 0).expect("a cell");
    assert_eq!(cell.contents(), "X");
    assert_eq!(cell.fgcolor(), vt100::Color::Idx(1));
}

/// The cut cell keeps its own colour, and the program keeps its colour, cursor,
/// saved cursor, scroll region and origin mode.
#[test]
fn origin_mode_and_colours_survive_a_cut() {
    let mut parser = parser(concat!(
        "\x1b[44m\x1b[1;79H\u{4e2d}",
        "\x1b[3;7H\x1b7",
        "\x1b[2;4r\x1b[?6h\x1b[31;42m\x1b[2;5H",
    ));

    narrow(&mut parser);

    let blank = parser.screen().cell(0, 78).expect("a cell");
    assert_eq!(blank.contents(), "");
    assert!(!blank.is_wide());
    assert_eq!(blank.bgcolor(), vt100::Color::Idx(4));
    parser.process(b"X\x1b[1;1HY\x1b8Z");
    let typed = parser.screen().cell(2, 4).expect("a cell");
    assert_eq!(typed.contents(), "X");
    assert_eq!(typed.fgcolor(), vt100::Color::Idx(1));
    assert_eq!(typed.bgcolor(), vt100::Color::Idx(2));
    assert_eq!(contents(&parser, 1, 0), "Y");
    assert_eq!(contents(&parser, 2, 6), "Z");
}

#[test]
fn a_resize_that_cuts_nothing_is_a_plain_resize() {
    let text = "b".repeat(80);
    for program in ["", "\x1b[?1049h", "\x1b[?47h\x1b[?47l"] {
        // A wide character that ends in the new last column is not cut.
        let bytes = format!("{program}{text}\x1b[2;78H\u{4e2d}\x1b[3;1H{text}");
        for (rows, cols) in [(5, 79), (5, 90), (3, 80), (8, 80)] {
            let mut resized = parser(&bytes);
            let mut plain = parser(&bytes);

            set_size(&mut resized, rows, cols);
            plain.screen_mut().set_size(rows, cols);

            assert_eq!(
                format!("{:?}", resized.screen()),
                format!("{:?}", plain.screen()),
                "{program:?} to {rows}x{cols}"
            );
        }
    }
}
