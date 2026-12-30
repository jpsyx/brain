//! Key handlers for the captive overlay modals: command palette, confirm,
//! link-picker, brain-input, and help. Each is a no-op unless its modal is
//! open; while open the modal is captive (the event loop routes straight here).

use crossterm::event::{KeyCode, KeyModifiers};

use crate::tui::App;
use crate::tui::keymap::enter_inserts_newline;
use crate::tui::modal_state::{
    ConfirmChoice, ConfirmKind, ConfirmState, ManualSessionRenameState, SessionClosePickerState,
    SessionRenamePickerState,
};
use crate::tui::overlay::{Overlay, close_overlay, open_overlay, replace_overlay};
use crate::tui::palette::{EntryPickerStep, PaletteStep};

impl App {
    pub(crate) fn open_session_rename_picker(&mut self) {
        open_overlay(
            &mut self.overlay,
            Overlay::SessionRenamePicker(SessionRenamePickerState::new(
                self.brain.rename_session_rows(),
            )),
        );
    }

    pub(crate) fn open_session_close_picker(&mut self) {
        let rows = self.brain.close_session_rows();
        if rows.is_empty() {
            self.status
                .set_flash(crate::tui::modal_state::FlashKind::Info(
                    "No open sessions to close.".to_owned(),
                ));
            return;
        }
        let active = self.effective_brain_tab().and_then(|tab| {
            self.brain
                .projected_handles()
                .into_iter()
                .find(|handle| handle.tab == tab)
                .map(crate::tui::state::CloseTarget::Tab)
        });
        open_overlay(
            &mut self.overlay,
            Overlay::SessionClosePicker(SessionClosePickerState::new(rows, active)),
        );
    }
}

pub(crate) fn handle_session_close_picker_key(app: &mut App, key: &crossterm::event::KeyEvent) {
    let Some(Overlay::SessionClosePicker(state)) = app.overlay.as_mut() else {
        return;
    };
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Esc => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Char('c' | 'C') if ctrl => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Up => state.move_up(),
        KeyCode::Down => state.move_down(),
        KeyCode::Char('k' | 'K') if ctrl => state.move_up(),
        KeyCode::Char('j' | 'J') if ctrl => state.move_down(),
        KeyCode::Enter => {
            let selected = state.rows().get(state.selected()).cloned();
            if let Some(row) = selected {
                close_overlay(&mut app.overlay);
                app.close_session_target(row.target);
            }
        }
        _ => {}
    }
}

pub(crate) fn handle_session_rename_picker_key(app: &mut App, key: &crossterm::event::KeyEvent) {
    let Some(Overlay::SessionRenamePicker(state)) = app.overlay.as_mut() else {
        return;
    };
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Esc => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Char('c' | 'C') if ctrl => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Up => state.move_up(),
        KeyCode::Down => state.move_down(),
        KeyCode::Char('k' | 'K') if ctrl => state.move_up(),
        KeyCode::Char('j' | 'J') if ctrl => state.move_down(),
        KeyCode::Enter => {
            let selected = state.rows().get(state.selected()).cloned();
            if let Some(row) = selected
                && row.renameable
                && let Some(id) = row.id
            {
                replace_overlay(
                    &mut app.overlay,
                    Overlay::ManualSessionRename(ManualSessionRenameState::rename(id, &row.title)),
                );
            }
        }
        _ => {}
    }
}

pub(crate) fn handle_stuck_session_picker_key(app: &mut App, k: &crossterm::event::KeyEvent) {
    let Some(Overlay::StuckSessionPicker(picker)) = app.overlay.as_mut() else {
        return;
    };
    match picker.handle_key(*k) {
        PaletteStep::Continue => {}
        PaletteStep::Cancel => {
            close_overlay(&mut app.overlay);
        }
        PaletteStep::Confirm(session) => {
            close_overlay(&mut app.overlay);
            app.clear_stuck_session(session);
        }
    }
}

pub(crate) fn handle_manual_session_rename_key(app: &mut App, key: &crossterm::event::KeyEvent) {
    let Some(Overlay::ManualSessionRename(state)) = app.overlay.as_mut() else {
        return;
    };
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Esc => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Char('c' | 'C') if ctrl => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Enter => {
            let target = state.target();
            let input = state.buffer.clone();
            let titles: Vec<String> =
                std::iter::once(crate::manual_session::MAIN_SESSION_TITLE.to_owned())
                    .chain(
                        app.brain
                            .manual_session_rows()
                            .into_iter()
                            .filter(|row| row.id != target)
                            .map(|row| row.title),
                    )
                    .collect();
            match crate::manual_session::ManualSessionName::parse(&input, &titles) {
                Ok(name) => match app.rename_manual_session(target, &name) {
                    Ok(()) => {
                        close_overlay(&mut app.overlay);
                    }
                    Err(error) => {
                        if let Some(Overlay::ManualSessionRename(state)) = app.overlay.as_mut() {
                            state.error = Some(format!("Session could not be renamed: {error:#}"));
                        }
                    }
                },
                Err(crate::manual_session::ManualSessionNameError::Blank) => {
                    state.error = Some("Session name cannot be blank".to_owned());
                }
                Err(crate::manual_session::ManualSessionNameError::Duplicate) => {
                    let title = titles
                        .iter()
                        .find(|title| title.eq_ignore_ascii_case(input.trim()))
                        .map_or_else(|| input.trim(), String::as_str);
                    state.error = Some(format!("A session named {title} is already open"));
                }
            }
        }
        KeyCode::Char('u' | 'U') if ctrl => {
            state.buffer.clear();
            state.error = None;
        }
        KeyCode::Backspace => {
            state.buffer.pop();
            state.error = None;
        }
        KeyCode::Char(character)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                && !character.is_control() =>
        {
            state.buffer.push(character);
            state.error = None;
        }
        _ => {}
    }
}

pub(crate) fn handle_palette_key(app: &mut App, k: &crossterm::event::KeyEvent, _ctrl: bool) {
    let Some(Overlay::CommandPalette(palette)) = app.overlay.as_mut() else {
        return;
    };
    match palette.handle_key(*k) {
        PaletteStep::Continue => {}
        PaletteStep::Cancel => {
            close_overlay(&mut app.overlay);
        }
        PaletteStep::Confirm(command) => app.execute_command(command),
    }
}

/// The "which task?" picker a task command raises when nothing was
/// highlighted. Confirming runs the command it was opened for.
pub(crate) fn handle_task_target_picker_key(app: &mut App, k: &crossterm::event::KeyEvent) {
    let Some(Overlay::TaskTargetPicker(picker)) = app.overlay.as_mut() else {
        return;
    };
    let command = picker.command();
    match picker.handle_key(*k) {
        PaletteStep::Continue => {}
        PaletteStep::Cancel => {
            close_overlay(&mut app.overlay);
        }
        PaletteStep::Confirm(choice) => {
            close_overlay(&mut app.overlay);
            app.run_task_command(command, &choice);
        }
    }
}

/// The "which file or directory?" picker an entry command raises when nothing
/// was highlighted.
pub(crate) fn handle_entry_target_picker_key(app: &mut App, k: &crossterm::event::KeyEvent) {
    let Some(Overlay::EntryTargetPicker(picker)) = app.overlay.as_mut() else {
        return;
    };
    let command = picker.command();
    match picker.handle_key(*k) {
        EntryPickerStep::Continue => {}
        EntryPickerStep::Cancel => {
            close_overlay(&mut app.overlay);
        }
        EntryPickerStep::Confirm(path) => {
            close_overlay(&mut app.overlay);
            app.run_entry_command(command, &path);
        }
    }
}

/// Take the active confirm modal and dispatch its Yes path to the right
/// action handler. No-op when no confirm is open.
pub(crate) fn run_confirm_yes(app: &mut App) {
    let Some(c) = take_task_confirmation(app) else {
        return;
    };
    match c.kind {
        ConfirmKind::MarkComplete => {
            if let Some((identity, today)) = c.completion {
                app.queue_completion(identity, today);
            } else {
                app.task_change_error(format!(
                    "{} confirmation has no captured identity; confirm again",
                    c.task_id
                ));
            }
        }
        ConfirmKind::GenerateAgenda => app.run_generate_agenda(),
        ConfirmKind::RunTriage => app.run_triage(),
    }
}

/// Take the active confirm modal and run its Skip path. Only the
/// daily-triage modal offers Skip; other kinds have no Skip button, so
/// this is a no-op for them (defensive — the key handler already gates
/// `s` on `has_skip`).
pub(crate) fn run_confirm_skip(app: &mut App) {
    let Some(c) = take_task_confirmation(app) else {
        return;
    };
    if c.kind == ConfirmKind::RunTriage {
        app.skip_triage();
    }
}

/// Resolve the confirm modal by the button the user landed on: `Yes` runs
/// the action, `No` cancels, `Skip` runs the skip path.
pub(crate) fn run_confirm_choice(app: &mut App, choice: ConfirmChoice) {
    match choice {
        ConfirmChoice::Yes => run_confirm_yes(app),
        ConfirmChoice::No => {
            close_overlay(&mut app.overlay);
        }
        ConfirmChoice::Skip => run_confirm_skip(app),
    }
}

pub(crate) fn handle_confirm_key(app: &mut App, k: &crossterm::event::KeyEvent, ctrl: bool) {
    if !matches!(app.overlay, Some(Overlay::TaskConfirmation(_))) {
        return;
    }
    match k.code {
        // Cancel paths: Esc / Ctrl-C / N / explicit No-then-Enter (the
        // "Enter with No focused" case is handled below).
        KeyCode::Esc | KeyCode::Char('n' | 'N') => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Char('c') if ctrl => {
            close_overlay(&mut app.overlay);
        }
        // Y immediately confirms regardless of which button is focused.
        KeyCode::Char('y' | 'Y') => run_confirm_yes(app),
        // S immediately skips, but only on modals that offer a Skip button
        // (the daily-triage nudge). Ignored elsewhere.
        KeyCode::Char('s' | 'S') if matches!(app.overlay.as_ref(), Some(Overlay::TaskConfirmation(confirm)) if confirm.has_skip()) =>
        {
            run_confirm_skip(app);
        }
        // Enter resolves with the currently-focused button.
        KeyCode::Enter => {
            if let Some(choice) = app.overlay.as_ref().and_then(Overlay::confirm_focus) {
                run_confirm_choice(app, choice);
            }
        }
        // Button focus movement. Left group steps toward Yes; right group
        // steps toward No / Skip. Clamped at the ends.
        KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab => {
            if let Some(Overlay::TaskConfirmation(confirm)) = app.overlay.as_mut() {
                confirm.focus_prev();
            }
        }
        KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => {
            if let Some(Overlay::TaskConfirmation(confirm)) = app.overlay.as_mut() {
                confirm.focus_next();
            }
        }
        _ => {}
    }
}

/// Handle a keystroke for the link-picker modal. ↑/↓ (and Ctrl+J / Ctrl+K)
/// move the selection; a digit jumps to and opens that numbered row; Enter
/// opens the highlighted link; Esc / Ctrl+C dismiss. Other keys are
/// swallowed — the modal is captive until resolved.
pub(crate) fn handle_link_picker_key(app: &mut App, k: &crossterm::event::KeyEvent, ctrl: bool) {
    let Some(Overlay::LinkPicker(picker)) = app.overlay.as_mut() else {
        return;
    };
    match k.code {
        KeyCode::Esc => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Char('c') if ctrl => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Up => picker.move_up(),
        KeyCode::Down => picker.move_down(),
        KeyCode::Char('k' | 'K') if ctrl => picker.move_up(),
        KeyCode::Char('j' | 'J') if ctrl => picker.move_down(),
        // A bare digit is a direct jump-and-open on that numbered row,
        // mirroring the brain menu's numbered selection.
        KeyCode::Char(c) if !ctrl && c.is_ascii_digit() => {
            if let Some(n) = c.to_digit(10) {
                if picker.select_number(n as usize) {
                    app.open_selected_link();
                }
            }
        }
        KeyCode::Enter => app.open_selected_link(),
        _ => {}
    }
}

/// Handle the shared-workspace assignee filter. The numbered rows mirror the
/// link picker, but choosing a row changes the in-process task filter instead
/// of opening a URL.
pub(crate) fn handle_assignee_filter_key(
    app: &mut App,
    k: &crossterm::event::KeyEvent,
    ctrl: bool,
) {
    let Some(Overlay::AssigneeFilter(picker)) = app.overlay.as_mut() else {
        return;
    };
    let apply = match k.code {
        KeyCode::Esc => {
            close_overlay(&mut app.overlay);
            return;
        }
        KeyCode::Char('c') if ctrl => {
            close_overlay(&mut app.overlay);
            return;
        }
        KeyCode::Up => {
            picker.move_up();
            false
        }
        KeyCode::Down => {
            picker.move_down();
            false
        }
        KeyCode::Char('k' | 'K') if ctrl => {
            picker.move_up();
            false
        }
        KeyCode::Char('j' | 'J') if ctrl => {
            picker.move_down();
            false
        }
        KeyCode::Char(c) if !ctrl && c.is_ascii_digit() => c
            .to_digit(10)
            .is_some_and(|number| picker.select_number(number as usize)),
        KeyCode::Enter => true,
        _ => false,
    };
    if apply {
        let selected = picker.selected_user();
        close_overlay(&mut app.overlay);
        app.tasks.set_assignment_filter(selected);
    }
}

pub(crate) fn handle_brain_input_key(app: &mut App, k: &crossterm::event::KeyEvent, ctrl: bool) {
    if !matches!(app.overlay, Some(Overlay::BrainInput(_))) {
        return;
    }
    let alt = k.modifiers.contains(KeyModifiers::ALT);
    match k.code {
        KeyCode::Esc => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Char('c') if ctrl => {
            close_overlay(&mut app.overlay);
        }
        // Alt+Enter inserts a newline instead of sending, so the user can
        // compose a multiline message. See `enter_inserts_newline` for why
        // Alt+Enter rather than Shift+Enter.
        KeyCode::Enter if enter_inserts_newline(alt) => {
            if let Some(Overlay::BrainInput(state)) = app.overlay.as_mut() {
                state.buffer.push('\n');
            }
        }
        KeyCode::Enter => {
            // Take ownership so `finalize` can move the buffer + context.
            let Some(Overlay::BrainInput(state)) = close_overlay(&mut app.overlay) else {
                return;
            };
            if let Some(message) = state.finalize() {
                // Open / focus the persistent brain panel and seed it with the
                // composed message (task context prefix already applied).
                app.send_brain_prompt(&message);
            }
        }
        KeyCode::Char('u') if ctrl => {
            if let Some(Overlay::BrainInput(state)) = app.overlay.as_mut() {
                state.buffer.clear();
            }
        }
        KeyCode::Backspace => {
            if let Some(Overlay::BrainInput(state)) = app.overlay.as_mut() {
                state.buffer.pop();
            }
        }
        KeyCode::Char(c) if !ctrl => {
            if let Some(Overlay::BrainInput(state)) = app.overlay.as_mut() {
                state.buffer.push(c);
            }
        }
        _ => {}
    }
}

/// Handle a keystroke for the keyboard-shortcuts help modal. `j`/`k`/arrows
/// scroll the (possibly long) list; `g`/`G` jump to the ends; `?` / `q` /
/// `Esc` / `Ctrl+C` dismiss it. Captive while open.
pub(crate) fn handle_help_key(app: &mut App, k: &crossterm::event::KeyEvent, ctrl: bool) {
    let Some(Overlay::Help(help)) = app.overlay.as_mut() else {
        return;
    };
    match k.code {
        KeyCode::Char('q' | 'Q' | '?') | KeyCode::Esc => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Char('c') if ctrl => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Char('j') | KeyCode::Down => help.scroll = help.scroll.saturating_add(1),
        KeyCode::Char('k') | KeyCode::Up => help.scroll = help.scroll.saturating_sub(1),
        KeyCode::Char('g') | KeyCode::Home => help.scroll = 0,
        KeyCode::PageDown => help.scroll = help.scroll.saturating_add(10),
        KeyCode::PageUp => help.scroll = help.scroll.saturating_sub(10),
        _ => {}
    }
}

/// Keys for the live sync-log modal.
///
/// The modal follows the tail by default (`scroll: u16::MAX` is clamped to the
/// last page when drawn), so `k` steps back through history and `G` returns to
/// following.
pub(crate) fn handle_sync_log_key(app: &mut App, k: &crossterm::event::KeyEvent) {
    let Some(Overlay::SyncLog(log)) = app.overlay.as_mut() else {
        return;
    };
    match k.code {
        KeyCode::Char('q' | 'Q') | KeyCode::Esc => {
            close_overlay(&mut app.overlay);
        }
        KeyCode::Char('j') | KeyCode::Down => log.scroll = log.scroll.saturating_add(1),
        KeyCode::Char('k') | KeyCode::Up => log.scroll = log.scroll.saturating_sub(1),
        KeyCode::Char('g') | KeyCode::Home => log.scroll = 0,
        KeyCode::Char('G') | KeyCode::End => log.scroll = u16::MAX,
        KeyCode::PageDown => log.scroll = log.scroll.saturating_add(10),
        KeyCode::PageUp => log.scroll = log.scroll.saturating_sub(10),
        _ => {}
    }
}

fn take_task_confirmation(app: &mut App) -> Option<ConfirmState> {
    match close_overlay(&mut app.overlay) {
        Some(Overlay::TaskConfirmation(confirm)) => Some(confirm),
        other => {
            app.overlay = other;
            None
        }
    }
}
