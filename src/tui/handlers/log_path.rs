//! Captive keys for the Copy-current-log-path modal.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyModifiers};

use crate::tui::App;
use crate::tui::logs_view::{LogKind, LogsView};
use crate::tui::modal_state::LogCopyStatus;
use crate::tui::overlay::{Overlay, close_overlay};

enum After {
    Copy(PathBuf),
    Open(PathBuf),
    View(PathBuf),
}

pub(crate) fn handle_log_path_key(app: &mut App, key: &crossterm::event::KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let plain = !key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
    let after = {
        let Some(Overlay::LogPath(state)) = app.overlay.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Esc => {
                close_overlay(&mut app.overlay);
                return;
            }
            KeyCode::Char('c' | 'C') if ctrl => {
                close_overlay(&mut app.overlay);
                return;
            }
            KeyCode::Char('q') if plain => {
                close_overlay(&mut app.overlay);
                return;
            }
            KeyCode::Char('j') if plain => {
                state.move_down();
                None
            }
            KeyCode::Down => {
                state.move_down();
                None
            }
            KeyCode::Char('k') if plain => {
                state.move_up();
                None
            }
            KeyCode::Up => {
                state.move_up();
                None
            }
            KeyCode::Char('g') if plain => {
                state.jump_first();
                None
            }
            KeyCode::Char('G') if plain => {
                state.jump_last();
                None
            }
            KeyCode::Char(digit @ '1'..='9') if plain => {
                if let Some(number) = digit.to_digit(10) {
                    state.select_number(number as usize);
                }
                None
            }
            KeyCode::Enter => state
                .selected_path()
                .map(|path| After::Copy(path.to_path_buf())),
            KeyCode::Char('c') if plain => state
                .selected_path()
                .map(|path| After::Copy(path.to_path_buf())),
            KeyCode::Char('o') if plain => state
                .selected_path()
                .map(|path| After::Open(path.to_path_buf())),
            KeyCode::Char('v') if plain => state
                .selected_path()
                .map(|path| After::View(path.to_path_buf())),
            _ => None,
        }
    };
    match after {
        Some(After::Copy(path)) => {
            let status = LogCopyStatus::for_path(&path);
            if let Some(Overlay::LogPath(state)) = app.overlay.as_mut() {
                state.copy_status = status;
                state.feedback = None;
            }
        }
        Some(After::Open(path)) => {
            let feedback = match crate::open_target::open_text_file(&path) {
                Ok(()) => "Opened in text editor".to_owned(),
                Err(error) => format!("Could not open in text editor: {error:#}"),
            };
            if let Some(Overlay::LogPath(state)) = app.overlay.as_mut() {
                state.feedback = Some(feedback);
            }
        }
        Some(After::View(path)) => {
            close_overlay(&mut app.overlay);
            app.shell
                .show_logs(LogsView::load_file(LogKind::Brain, &path));
            app.shell.focus_tasks();
        }
        None => {}
    }
}
