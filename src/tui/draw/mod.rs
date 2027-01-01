//! The main draw entry plus the tasks / brain panels and small draw helpers:
//!   - `tasks_panel` — the tasks main-view panel
//!   - `brain_panel`: the selected agent frontend's PTY panel
//!   - `layout`      — wrapped-row offsets, selection band, brighten, flash,
//!     modal centering

mod brain_panel;
pub(crate) mod error;
pub(crate) mod geometry;
pub(crate) mod layout;
pub(super) mod tasks_panel;

use ratatui::{Frame, layout::Rect};

use crate::main_view::MainView;
use crate::tui::App;
use crate::tui::draw::brain_panel::{BrainPanelContext, draw_brain};
use crate::tui::draw::tasks_panel::{TasksPanelContext, draw_tasks};
use crate::tui::draw_assignee::draw_assignee_filter;
use crate::tui::draw_help::draw_help;
use crate::tui::draw_modals::{
    draw_brain_input, draw_capture_note, draw_confirm, draw_link_picker, draw_log_path,
    draw_log_search, draw_manual_session_rename, draw_session_close_picker,
    draw_session_rename_picker,
};
use crate::tui::draw_palette::{
    draw_entry_target_picker, draw_palette, draw_stuck_session_picker, draw_task_target_picker,
};
use crate::tui::draw_sync_log::{draw_sync_log, sync_log_body};
use crate::tui::logs_view::draw_logs;
use crate::tui::model::{Panel, SessionCloseKind};
use crate::tui::overlay::Overlay;
use crate::tui::state::BrainDirView;

pub(crate) fn draw(f: &mut Frame, app: &mut App) {
    let total = f.area();
    app.shell.record_terminal_area(total);
    let error_height = app
        .status
        .error()
        .map_or(0, |message| error::error_banner_height(message, total));
    let pending = app.services.pending_task_changes();
    let geom = geometry::compute_shell_geometry(
        total,
        error_height,
        pending > 0,
        app.status.available_update().is_some(),
        app.brain.any_panel_visible(),
        app.shell.panel_side(),
        app.brain.tab_titles().len(),
    );

    if let (Some(message), Some(band)) = (app.status.error(), geom.error_band) {
        error::draw_error_in_band(f, message, app.overlay.is_none(), band);
    }
    if let Some(status) = geom.pending_band {
        f.render_widget(
            ratatui::widgets::Paragraph::new(format!(
                " Saving {pending} task change{}…",
                if pending == 1 { "" } else { "s" }
            ))
            .style(ratatui::style::Style::default().fg(crate::render::TEXT_DIM)),
            status,
        );
    }
    if let (Some(update), Some(notice)) = (app.status.available_update(), geom.update_band) {
        render_update_notice_in_band(f, notice, update);
    }

    let area = geom.content_area;
    let main_area = geom.main_area;
    let brain_area = geom.brain_area;

    // Record the brain panel's rect so the mouse handler can hit-test the wheel.
    app.shell.record_brain_rect(brain_area);

    match app.shell.main_view() {
        MainView::Tasks => {
            let context = TasksPanelContext {
                split_pane_open: app.brain.any_panel_visible(),
                focused: app.shell.focus() == Panel::Tasks,
                flash: app.status.flash(),
                sync_status: app.status.sync_status(),
                persistent_warning: app.status.persistent_warning(),
            };
            draw_tasks(f, &mut app.tasks, &context, main_area);
        }
        MainView::BrainSearch => match app.shell.brain_dir_view() {
            BrainDirView::Search => app.shell.render_search(f, main_area),
            BrainDirView::Tree => app.shell.render_tree(f, main_area),
        },
        MainView::Logs => draw_logs(f, app.shell.logs_view_mut(), main_area),
    }
    if let Some(brain_rect) = brain_area
        && let Some(active_tab) = app.effective_brain_tab()
        && let Some(active_index) = app.active_brain_tab_index()
    {
        let workspace_name = app.context.workspace().name().as_str().to_owned();
        let agent = app.context.agent_kind().label().to_owned();
        let alert = app.status.alert().map(str::to_owned);
        let active_phase = app
            .active_brain_phase()
            .unwrap_or(crate::tui::state::AdmissionPhase::Live);
        let mut context = BrainPanelContext {
            focused: app.shell.focus() == Panel::Brain,
            tab_titles: app.brain.tab_titles(),
            active_tab,
            active_phase,
            active_close_kind: if app.brain.is_manual_session_tab(active_tab) {
                Some(SessionCloseKind::Manual)
            } else if app.brain.is_skill_session_tab(active_tab) {
                Some(SessionCloseKind::Skill)
            } else {
                None
            },
            active_index,
            workspace_name,
            session_title: app.active_brain_tab_title().map(str::to_owned),
            agent,
            alert,
            stopped: app
                .brain
                .admissions()
                .find_by_tab(active_tab)
                .filter(|entry| entry.phase == crate::tui::state::AdmissionPhase::Stopped)
                .and_then(|entry| entry.note.clone()),
            controller: app.active_brain_controller_mut(),
        };
        draw_brain(f, &mut context, brain_rect);
    }

    // The same enum that routes input selects the one modal drawn over both
    // panels. No precedence chain exists because simultaneous overlays cannot
    // be represented.
    // Re-read every frame so the sync-log modal tails a running sync. Read
    // before the overlay borrow so the two don't overlap.
    let sync_log = matches!(app.overlay, Some(Overlay::SyncLog(_))).then(|| {
        if app.services.sync_engine_bound() {
            app.sync_engine_status_lines()
        } else {
            sync_log_body(
                crate::sync::current::live_log(app.context.workspace().paths()).as_deref(),
            )
        }
    });
    match app.overlay.as_mut() {
        Some(Overlay::CommandPalette(state)) => draw_palette(f, state, area),
        Some(Overlay::TaskTargetPicker(state)) => draw_task_target_picker(f, state, area),
        Some(Overlay::EntryTargetPicker(state)) => draw_entry_target_picker(f, state, area),
        Some(Overlay::BrainInput(state)) => draw_brain_input(f, state, area),
        Some(Overlay::TaskRemoval(state)) => crate::tui::task_removal::draw(f, state, area),
        Some(Overlay::Share(state)) => crate::tui::share::draw(f, state, area),
        Some(Overlay::CaptureNote(state)) => draw_capture_note(f, state, area),
        Some(Overlay::ManualSessionRename(state)) => draw_manual_session_rename(f, state, area),
        Some(Overlay::SessionClosePicker(state)) => draw_session_close_picker(f, state, area),
        Some(Overlay::SessionRenamePicker(state)) => draw_session_rename_picker(f, state, area),
        Some(Overlay::StuckSessionPicker(state)) => draw_stuck_session_picker(f, state, area),
        Some(Overlay::TaskConfirmation(state)) => draw_confirm(f, state, area),
        Some(Overlay::SearchConfirmation(state)) => {
            crate::confirm::draw_modal(f, state, main_area);
        }
        Some(Overlay::LinkPicker(state)) => draw_link_picker(f, state, area),
        Some(Overlay::AssigneeFilter(state)) => draw_assignee_filter(f, state, area),
        Some(Overlay::Help(state)) => draw_help(f, state, area),
        Some(Overlay::SyncLog(state)) => {
            draw_sync_log(f, state, sync_log.unwrap_or_default(), area);
        }
        Some(Overlay::LogPath(state)) => draw_log_path(f, state, area),
        Some(Overlay::LogSearch(state)) => draw_log_search(f, state, area),
        Some(Overlay::SyncConflicts(review)) => crate::tui::sync_conflicts::draw(f, review, area),
        None => {}
    }
    crate::screen_text::restore(f.buffer_mut());
}

fn render_update_notice_in_band(
    f: &mut Frame,
    notice: Rect,
    update: &crate::tui::update_notice::AvailableUpdate,
) {
    let color = if update.migration_pending {
        ratatui::style::Color::LightYellow
    } else {
        crate::render::TEXT_DIM
    };
    f.render_widget(
        ratatui::widgets::Paragraph::new(crate::tui::update_notice::format_update_strip(update))
            .style(ratatui::style::Style::default().fg(color)),
        notice,
    );
}
