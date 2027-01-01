//! The interactive log browser for unfiltered `brain logs` runs.
//!
//! Renders on `/dev/tty` so stdout is never claimed, and always restores
//! the terminal on the way out.

use std::fs::File;
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use chrono::{Local, NaiveDate};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};

use crate::logging::index::{LogFileEntry, matches_query};

use super::list::{format_size, format_time_range};

mod render;
mod state;

use render::draw;
use state::{Effect, PickerState};
#[cfg(test)]
use state::{Mode, details_text};

/// Restores raw mode and the main screen on every exit path, including
/// setup failures after raw mode or the alternate screen was entered.
struct TerminalRestore {
    tty: Option<File>,
    entered: bool,
}

impl Drop for TerminalRestore {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        if self.entered
            && let Some(mut tty) = self.tty.take()
        {
            let _ = execute!(tty, LeaveAlternateScreen);
        }
    }
}

/// Open the browser over `entries`. `start_in_filter` focuses the live
/// filter input immediately (the `brain logs search` form).
pub fn run(entries: Vec<LogFileEntry>, start_in_filter: bool) -> Result<()> {
    enable_raw_mode().context("enable terminal raw mode for the log browser")?;
    let mut restore = TerminalRestore {
        tty: None,
        entered: false,
    };
    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .context("open /dev/tty for the log browser")?;
    restore.tty = tty.try_clone().ok();
    execute!(tty, EnterAlternateScreen).context("enter the log browser screen")?;
    restore.entered = true;
    let backend_file = tty.try_clone().context("clone /dev/tty for rendering")?;
    let mut terminal = Terminal::new(CrosstermBackend::new(backend_file))
        .context("create the log browser terminal")?;
    let mut state = PickerState::new(entries, start_in_filter, Local::now().date_naive());
    let loop_result = run_loop(&mut terminal, &mut state);
    let _ = terminal.show_cursor();
    drop(restore);
    loop_result
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<File>>,
    state: &mut PickerState,
) -> Result<()> {
    loop {
        terminal
            .draw(|frame| draw(frame, state))
            .context("draw the log browser")?;
        let Event::Key(key) = crossterm::event::read().context("read a log browser key")? else {
            continue;
        };
        match state.handle_key(key) {
            Effect::None => {}
            Effect::Quit => return Ok(()),
            Effect::Copy(path) => {
                state.status = Some(match crate::clipboard::copy_path(&path) {
                    Ok(report) => {
                        format!("✓ Copied {} via {}", path.display(), report.detail)
                    }
                    Err(error) => format!(
                        "❌ Could not copy log path: {}",
                        crate::logging::format_error_chain(error.as_ref())
                    ),
                });
            }
            Effect::Open(path) => {
                state.status = Some(match crate::open_target::open_text_file(&path) {
                    Ok(()) => format!("✓ Opened {}", path.display()),
                    Err(error) => format!(
                        "❌ Could not open log file: {}",
                        crate::logging::format_error_chain(error.as_ref())
                    ),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Local, NaiveDate, TimeZone as _};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::logging::ProcessRole;

    fn entry(name: &str, role: ProcessRole, workspace: &str, hour: u32) -> LogFileEntry {
        let started = Local
            .with_ymd_and_hms(2026, 12, 6, hour, 0, 0)
            .single()
            .expect("local time");
        LogFileEntry {
            path: PathBuf::from(format!("/logs/{name}")),
            date: started.date_naive(),
            started_at: started,
            ended_at: Some(started),
            active: false,
            role,
            workspace: workspace.to_owned(),
            pid: Some(111),
            size_bytes: 42,
        }
    }

    fn state(start_in_filter: bool) -> PickerState {
        PickerState::new(
            vec![
                entry("a.log", ProcessRole::Tui, "brain", 9),
                entry("b.log", ProcessRole::Server, "family", 10),
                entry("c.log", ProcessRole::Cli, "brain", 11),
            ],
            start_in_filter,
            NaiveDate::from_ymd_opt(2026, 12, 6).expect("date"),
        )
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn a_tab_keeps_its_column_in_the_log_browser() {
        let mut picker = state(true);
        picker.entries = vec![entry("tab\there.log", ProcessRole::Tui, "brain", 9)];
        picker.query = "ab\the".to_owned();
        picker.status = Some("copy\tfailed \u{ff76}\u{ff9e}X".to_owned());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 20)).expect("terminal");
        for (mode, expected) in [
            (
                state::Mode::Browse,
                ["/ab he", "tab here.log", "copy failed \u{ff76}\u{ff9e}X"],
            ),
            (
                state::Mode::Details,
                ["/ab he", "tab here.log", "copy failed \u{ff76}\u{ff9e}X"],
            ),
        ] {
            picker.mode = mode;
            terminal
                .draw(|frame| render::draw(frame, &picker))
                .expect("draw");
            let screen: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect();
            for text in expected {
                assert!(screen.contains(text), "{text}: {screen}");
            }
        }
    }

    #[test]
    fn navigation_wraps_and_jumps_to_the_ends() {
        let mut picker = state(false);
        picker.handle_key(key(KeyCode::Char('k')));
        assert_eq!(
            picker.selected, 2,
            "up from the first row wraps to the last"
        );
        picker.handle_key(key(KeyCode::Char('j')));
        assert_eq!(
            picker.selected, 0,
            "down from the last row wraps to the first"
        );
        picker.handle_key(key(KeyCode::Down));
        assert_eq!(picker.selected, 1);
        picker.handle_key(key(KeyCode::Char('G')));
        assert_eq!(picker.selected, 2);
        picker.handle_key(key(KeyCode::Char('g')));
        assert_eq!(picker.selected, 0);
    }

    #[test]
    fn search_starts_filtering_and_letters_type_instead_of_acting() {
        let mut picker = state(true);
        assert_eq!(picker.mode, Mode::Filter);
        for ch in "server".chars() {
            assert_eq!(picker.handle_key(key(KeyCode::Char(ch))), Effect::None);
        }
        assert_eq!(picker.query, "server");
        let filtered = picker.filtered();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].role, ProcessRole::Server);
        // `j` is text while filtering, never a navigation or quit key.
        picker.handle_key(key(KeyCode::Backspace));
        assert_eq!(picker.query, "serve");
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.mode, Mode::Browse);
    }

    #[test]
    fn enter_shows_details_and_copy_open_quit_return_effects() {
        let mut picker = state(false);
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.mode, Mode::Details);
        let first = PathBuf::from("/logs/a.log");
        assert_eq!(
            picker.handle_key(key(KeyCode::Char('c'))),
            Effect::Copy(first.clone())
        );
        assert_eq!(
            picker.handle_key(key(KeyCode::Char('o'))),
            Effect::Open(first)
        );
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.mode, Mode::Browse);
        assert_eq!(picker.handle_key(key(KeyCode::Char('q'))), Effect::Quit);
        assert_eq!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Effect::Quit
        );
        let details = details_text(&entry("a.log", ProcessRole::Tui, "brain", 9));
        assert!(details.contains("Path:      /logs/a.log"), "{details}");
        assert!(details.contains("Role:      tui"), "{details}");
    }
}
