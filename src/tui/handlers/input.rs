//! Raw input forwarding: mouse-wheel routing between the two panels and
//! keystroke forwarding into the brain PTY's stdin.

use crossterm::event::KeyCode;

use crate::tui::App;
use crate::tui::keymap::{key_to_bytes, panel_at};
use crate::tui::model::Panel;

/// Number of tasks a single wheel notch moves the selection in the tasks
/// panel, and the rows it scrolls the brain panel's history. Kept modest so
/// trackpad inertia (many events) stays controllable.
const WHEEL_TASKS: usize = 1;
const WHEEL_ROWS: usize = 3;

#[must_use]
pub(crate) const fn brain_key_starts_turn(code: KeyCode) -> bool {
    matches!(code, KeyCode::Enter)
}

/// How many rows a single Alt+U / Alt+D press moves: half the focused pane's
/// visible rows, never less than one so a tiny (or zero-height) pane still
/// advances instead of freezing.
pub(crate) fn half_page_step(visible_rows: u16) -> usize {
    (usize::from(visible_rows) / 2).max(1)
}

/// Route a mouse wheel event to whichever panel the cursor is over. The
/// tasks panel moves its selection (mirroring j/k); the brain panel scrolls
/// its vt100 scrollback. Modals are captive, so wheel events are ignored
/// while any overlay is open.
pub(crate) fn handle_mouse(app: &mut App, me: crossterm::event::MouseEvent) {
    use crossterm::event::MouseEventKind;

    // True modal overlays are captive — swallow the wheel entirely.
    if app.overlay.is_some() {
        return;
    }

    let up = match me.kind {
        MouseEventKind::ScrollUp => true,
        MouseEventKind::ScrollDown => false,
        _ => return,
    };

    app.sync_panel_geometry();
    match panel_at(app.shell.brain_rect(), me.column, me.row) {
        Panel::Brain => {
            if let Some(controller) = app.active_brain_controller_mut() {
                if up {
                    let _ = controller.scroll_up(WHEEL_ROWS);
                } else {
                    let _ = controller.scroll_down(WHEEL_ROWS);
                }
            }
        }
        Panel::Tasks => match app.shell.main_view() {
            crate::main_view::MainView::Tasks => {
                if up {
                    app.tasks.select_prev(WHEEL_TASKS);
                } else {
                    app.tasks.select_next(WHEEL_TASKS);
                }
            }
            crate::main_view::MainView::BrainSearch | crate::main_view::MainView::Logs => {
                app.shell.scroll_main_view_step(up, false);
            }
        },
    }
}

/// Forward a keystroke into the PTY's stdin. Alt+H / Alt+L are handled
/// upstream in `event_loop` and never reach here. Premature input while
/// `Starting` (no live transport yet) reports "Session is starting" without
/// sending bytes; `Closing` input is blocked; once `Live`, input forwards
/// immediately so Codex never deadlocks on its own ready event.
pub(crate) fn handle_brain_key(app: &mut App, k: &crossterm::event::KeyEvent, _ctrl: bool) -> bool {
    match app.active_brain_phase() {
        Some(crate::tui::state::AdmissionPhase::Stopped) => {
            if crate::tui::keymap::reopens_stopped_tab(k)
                && app
                    .effective_brain_tab()
                    .and_then(|tab| app.brain.admissions().find_by_tab(tab))
                    .and_then(|entry| entry.note.as_ref())
                    .is_some_and(|note| note.reopens)
            {
                app.execute_global_action(crate::tui::action::GlobalAction::RetryFailedSession);
            }
            return false;
        }
        Some(crate::tui::state::AdmissionPhase::Closing) | None => {
            return false;
        }
        Some(crate::tui::state::AdmissionPhase::Starting)
            if app.active_brain_controller().is_none() =>
        {
            app.status
                .set_flash(crate::tui::modal_state::FlashKind::Info(
                    "Session is starting".to_owned(),
                ));
            return false;
        }
        _ => {}
    }
    let mut alive = app
        .brain
        .main_controller()
        .is_some_and(|controller| controller.is_alive().unwrap_or(false));
    if !alive {
        return false;
    }

    let Some(bytes) = key_to_bytes(k) else {
        return false;
    };
    alive = app
        .brain
        .main_controller()
        .is_some_and(|controller| controller.is_alive().unwrap_or(false));
    if !alive {
        return false;
    }
    let starts_turn = brain_key_starts_turn(k.code);
    // Mark submission sent before attempting submit or raw terminal forwarding
    // (including Ctrl+J / uncertain partial writes) so no fresh auto-retry can
    // replay user input.
    app.brain.mark_resume_submission_sent();
    if let Some(controller) = app.brain.main_controller_mut() {
        // Typing snaps back to the live tail so the prompt is always in
        // view, even if the user had scrolled up through history.
        let _ = controller.scroll_to_bottom();
        let result = if starts_turn {
            controller.submit_now()
        } else {
            controller.forward_terminal_input(bytes)
        };
        if let Err(error) = result {
            crate::logging::log(format!("brain input failed: {error}"));
        } else if starts_turn {
            app.mark_brain_turn_started();
        }
    }
    false
}

/// Forward input to an Additional Manual, Skill, or selected Receiver tab.
/// Only Manual metadata can mark an interactive session active.
pub(crate) fn handle_session_tab_key(
    app: &mut App,
    k: &crossterm::event::KeyEvent,
    _ctrl: bool,
) -> bool {
    match app.active_brain_phase() {
        Some(crate::tui::state::AdmissionPhase::Stopped) => {
            if crate::tui::keymap::reopens_stopped_tab(k)
                && app
                    .effective_brain_tab()
                    .and_then(|tab| app.brain.admissions().find_by_tab(tab))
                    .and_then(|entry| entry.note.as_ref())
                    .is_some_and(|note| note.reopens)
            {
                app.execute_global_action(crate::tui::action::GlobalAction::RetryFailedSession);
            }
            return false;
        }
        Some(crate::tui::state::AdmissionPhase::Closing) | None => {
            return false;
        }
        Some(crate::tui::state::AdmissionPhase::Starting)
            if app.active_brain_controller().is_none() =>
        {
            app.status
                .set_flash(crate::tui::modal_state::FlashKind::Info(
                    "Session is starting".to_owned(),
                ));
            return false;
        }
        _ => {}
    }
    let alive = app
        .active_brain_controller()
        .is_some_and(|controller| controller.is_alive().unwrap_or(false));
    if !alive {
        return false;
    }
    if let Some(bytes) = key_to_bytes(k) {
        if let Some(controller) = app.active_brain_controller_mut() {
            let _ = controller.scroll_to_bottom();
            let result = if brain_key_starts_turn(k.code) {
                controller.submit_now()
            } else {
                controller.forward_terminal_input(bytes)
            };
            if let Err(error) = result {
                crate::logging::log(format!("session input failed: {error}"));
            } else if brain_key_starts_turn(k.code)
                && let Some(crate::tui::model::BrainTab::Session(id)) = app.effective_brain_tab()
            {
                app.mark_manual_session_turn_started(id);
            }
        }
    }
    false
}
