//! Captive keys for the Search-brain-logs modal. Plain letters always edit
//! the filter; commands live on Enter and Ctrl/Alt chords only.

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

pub(crate) fn handle_log_search_key(app: &mut App, key: &crossterm::event::KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let after = {
        let Some(Overlay::LogSearch(state)) = app.overlay.as_mut() else {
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
            KeyCode::Enter => state
                .selected_path()
                .map(|path| After::View(path.to_path_buf())),
            KeyCode::Char('o' | 'O') if ctrl => state
                .selected_path()
                .map(|path| After::Open(path.to_path_buf())),
            KeyCode::Char('y' | 'Y') if ctrl => state
                .selected_path()
                .map(|path| After::Copy(path.to_path_buf())),
            KeyCode::Char('c' | 'C') if alt => state
                .selected_path()
                .map(|path| After::Copy(path.to_path_buf())),
            KeyCode::Up => {
                state.move_up();
                None
            }
            KeyCode::Char('k' | 'K' | 'p' | 'P') if ctrl => {
                state.move_up();
                None
            }
            KeyCode::Down => {
                state.move_down();
                None
            }
            KeyCode::Char('j' | 'J' | 'n' | 'N') if ctrl => {
                state.move_down();
                None
            }
            KeyCode::PageUp => {
                state.page_up();
                None
            }
            KeyCode::PageDown => {
                state.page_down();
                None
            }
            KeyCode::Char('u' | 'U') if ctrl => {
                state.clear_query();
                None
            }
            KeyCode::Char('w' | 'W') if ctrl => {
                state.delete_word();
                None
            }
            KeyCode::Backspace => {
                state.pop_char();
                None
            }
            KeyCode::Char(character)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) && !character.is_control() =>
            {
                state.push_char(character);
                None
            }
            _ => None,
        }
    };
    match after {
        Some(After::Copy(path)) => {
            let feedback = LogCopyStatus::for_path(&path).line();
            if let Some(Overlay::LogSearch(state)) = app.overlay.as_mut() {
                state.feedback = Some(feedback);
            }
        }
        Some(After::Open(path)) => {
            let feedback = match crate::open_target::open_text_file(&path) {
                Ok(()) => "Opened in text editor".to_owned(),
                Err(error) => format!("Could not open in text editor: {error:#}"),
            };
            if let Some(Overlay::LogSearch(state)) = app.overlay.as_mut() {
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
