//! Per-surface key handlers (palette / confirm / brain-input / normal /
//! completion / brain / search), split by surface:
//!   - `overlay`    — the captive modal handlers
//!   - `capture_note` — the capture-note input modal
//!   - `tasks_view` — the tasks main view's normal + search key handlers
//!   - `input`      — mouse-wheel routing + brain-PTY keystroke forwarding

mod capture_note;
mod input;
mod log_path;
mod log_search;
mod logs;
mod overlay;
pub(super) mod tasks_view;

pub(crate) use capture_note::handle_capture_note_key;
pub(crate) use input::{half_page_step, handle_brain_key, handle_mouse, handle_session_tab_key};
pub(crate) use log_path::handle_log_path_key;
pub(crate) use log_search::handle_log_search_key;
pub(crate) use logs::handle_logs_key;
pub(crate) use overlay::{
    handle_assignee_filter_key, handle_brain_input_key, handle_confirm_key,
    handle_entry_target_picker_key, handle_help_key, handle_link_picker_key,
    handle_manual_session_rename_key, handle_palette_key, handle_session_close_picker_key,
    handle_session_rename_picker_key, handle_stuck_session_picker_key, handle_sync_log_key,
    handle_task_target_picker_key,
};
pub(crate) use tasks_view::{TaskSearchEffect, handle_normal_key, handle_search_key};

#[cfg(test)]
pub(crate) use input::brain_key_starts_turn;
#[cfg(test)]
pub(crate) use overlay::run_confirm_skip;
