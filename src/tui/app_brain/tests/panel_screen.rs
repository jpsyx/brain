//! What an agent prints, as the brain panel draws it.

use ratatui::{
    Terminal,
    backend::TestBackend,
    layout::Position,
    style::{Color, Modifier},
};

use super::*;
use crate::tui::draw::draw;

/// brain's screen, with the keyboard in the brain panel and a program in it.
struct Screen {
    app: App,
    terminal: Terminal<TestBackend>,
    temporary: tempfile::TempDir,
}

impl Screen {
    /// Runs `script` once the panel has its size, and waits for its last word.
    fn showing(script: &str, last_word: &str) -> Self {
        let temporary = tempfile::tempdir().expect("a directory");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        let command = format!("until [ -e go ]; do sleep 0.01; done; {script}; exec sleep 60");
        let panel = PtyPane::spawn_shell_command_with_env(&command, &[], temporary.path(), 24, 80)
            .expect("start a program");
        let controller = panel_controller(&app, panel);
        app.brain.install_main(controller);
        app.shell.focus_brain();
        let terminal = Terminal::new(TestBackend::new(160, 24)).expect("a terminal");
        let mut screen = Self {
            app,
            terminal,
            temporary,
        };
        screen.draw();
        std::fs::write(screen.temporary.path().join("go"), "").expect("start the script");
        for _ in 0..1000 {
            if screen
                .agent()
                .snapshot()
                .expect("a snapshot")
                .contains(last_word)
            {
                screen.draw();
                return screen;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the program did not print {last_word:?}");
    }

    fn agent(&mut self) -> &mut AgentController {
        self.app.brain.main_controller_mut().expect("an agent")
    }

    fn draw(&mut self) {
        let position = self.terminal.set_cursor_position(Position::ORIGIN);
        position.expect("a cursor");
        self.terminal
            .draw(|frame| draw(frame, &mut self.app))
            .expect("draw brain");
    }

    fn row(&self, row: u16) -> String {
        let buffer = self.terminal.backend().buffer();
        (0..buffer.area.width)
            .map(|column| buffer[(column, row)].symbol())
            .collect()
    }

    /// Where `text` starts on the screen.
    fn find(&self, text: &str) -> Option<Position> {
        (0..self.terminal.backend().buffer().area.height).find_map(|row| {
            let line = self.row(row);
            let column = line[..line.find(text)?].chars().count();
            Some(Position::new(u16::try_from(column).ok()?, row))
        })
    }

    /// The drawn block that marks the agent's cursor.
    fn cursor_blocks(&self) -> Vec<Position> {
        let buffer = self.terminal.backend().buffer();
        buffer
            .area
            .positions()
            .filter(|position| {
                let cell = &buffer[*position];
                cell.symbol() == "\u{2588}" && cell.fg == Color::Gray
            })
            .collect()
    }

    /// Where the terminal's own cursor is, or the top left when it is hidden.
    fn real_cursor(&mut self) -> Position {
        self.terminal.get_cursor_position().expect("a cursor")
    }
}

#[test]
fn faint_text_is_faint_until_its_reset() {
    let screen = Screen::showing(
        r"printf '\033[2mone\033[22m two \033[2mthree\033[0m four'",
        "four",
    );
    let is_faint = |word: &str| {
        let start = screen.find(word).expect("the word is drawn");
        screen.terminal.backend().buffer()[start]
            .modifier
            .contains(Modifier::DIM)
    };

    assert_eq!(
        ["one", "two", "three", "four"].map(is_faint),
        [true, false, true, false]
    );
}

/// 60 numbered rows, and a prompt below them.
const NUMBERED_ROWS: &str = "seq -f 'row %02g' 1 60; printf prompt";

#[test]
fn a_view_scrolled_back_a_little_shows_the_history_above_the_screen() {
    let mut screen = Screen::showing(NUMBERED_ROWS, "prompt");
    let last = screen.find("row 60").expect("the last row");
    let first = screen.find("row ").expect("the first row");

    screen.agent().scroll_up(3).expect("scroll");
    screen.draw();

    assert_eq!(screen.find("row 58").map(|cell| cell.y), Some(last.y + 1));
    assert_eq!(screen.find("prompt"), None);
    let topmost = screen.row(first.y);
    let number = 60 - (last.y - first.y) - 3;
    assert!(topmost.contains(&format!("row {number:02}")), "{topmost}");
}

/// The block belongs to the agent's own row. The terminal's cursor stays at the
/// live cursor's position while the user reads the history.
#[test]
fn the_cursor_block_leaves_with_its_row_and_comes_back() {
    let mut screen = Screen::showing(&format!("{NUMBERED_ROWS}; printf '\\033[3A mark'"), "mark");
    let block = screen.cursor_blocks();
    let real_cursor = screen.real_cursor();
    assert_eq!(block, [real_cursor]);

    screen.agent().scroll_up(2).expect("scroll");
    screen.draw();
    assert_eq!(
        screen.cursor_blocks(),
        [Position::new(block[0].x, block[0].y + 2)]
    );
    assert_eq!(screen.real_cursor(), real_cursor);

    screen.agent().scroll_up(2).expect("scroll");
    screen.draw();
    assert_eq!(screen.cursor_blocks(), []);
    assert_eq!(screen.real_cursor(), real_cursor);

    screen.agent().scroll_to_bottom().expect("scroll");
    screen.draw();
    assert_eq!(screen.cursor_blocks(), block);
    assert_eq!(screen.real_cursor(), real_cursor);
}

#[test]
fn a_replacement_character_keeps_its_column() {
    let mut screen = Screen::showing(
        r"printf 'a\357\277\275b c\342\202d \303'; sleep 0.1; printf '\251 end'",
        "end",
    );
    let drawn = "a\u{fffd}b c\u{fffd}d \u{e9} end";

    assert!(screen.find(drawn).is_some(), "{}", screen.row(1));
    let snapshot = screen.agent().snapshot().expect("a snapshot");
    assert!(snapshot.contains(drawn), "{snapshot}");
}

#[test]
fn the_character_after_a_half_width_mark_is_drawn() {
    let screen = Screen::showing("printf '\u{ff8a}\u{ff9e}LMN \u{ff76}\u{ff9f}X end'", "end");

    let drawn = "\u{ff8a}\u{ff9e}LMN \u{ff76}\u{ff9f}X end";
    assert!(screen.find(drawn).is_some(), "{}", screen.row(1));
}

/// The emulator gives U+17D8 two columns and ratatui counts three.
#[test]
fn the_character_after_khmer_sign_beyyal_is_drawn() {
    let screen = Screen::showing("printf 'a\\341\\237\\230XY end'", "end");
    let start = screen.find("a\u{17d8}").expect("the line is drawn");
    let buffer = screen.terminal.backend().buffer();
    let after: String = (3..9)
        .map(|offset| buffer[(start.x + offset, start.y)].symbol())
        .collect();

    assert_eq!(after, "XY end", "{}", screen.row(1));
}

/// A narrowing leaves history rows at their old width, so a wide character can
/// be cut by the panel's own edge, which is not always the screen's.
#[test]
fn a_history_character_cut_by_the_panel_edge_is_blank_until_widened() {
    for (glyph, cut) in [
        ("\u{4e2d}", " "),
        ("\u{2615}\u{fe0f}", " "),
        ("\u{2b50}\u{fe0f}", " "),
        // One column to the emulator, so nothing of it is cut off.
        ("\u{26a0}\u{fe0f}", "\u{26a0}\u{fe0f}"),
    ] {
        // The panel's last column once narrowed, and the character's column
        // once widened again.
        for (on_left, edge, widened) in [(false, 157, 158), (true, 78, 78)] {
            // The panel has 79 columns here and 78 after the narrowing.
            let script = format!(r"printf '\033[1;78H\033[41m{glyph}\033[999;1H\033[0m\nend'");
            let mut screen = Screen::showing(&script, "end");
            if on_left {
                screen.app.shell.toggle_panel_side();
            }
            screen.terminal.backend_mut().resize(158, 24);
            screen.draw();
            screen.agent().scroll_up(1).expect("scroll");
            screen.draw();

            let cell = &screen.terminal.backend().buffer()[(edge, 1)];
            let side = if on_left { "left" } else { "right" };
            assert_eq!(cell.symbol(), cut, "{glyph} on the {side}");
            assert_eq!(cell.bg, Color::Indexed(1), "{glyph} on the {side}");

            screen.terminal.backend_mut().resize(160, 24);
            screen.draw();
            let cell = &screen.terminal.backend().buffer()[(widened, 1)];
            assert_eq!(cell.symbol(), glyph, "{glyph} on the {side}, widened");
        }
    }
}
