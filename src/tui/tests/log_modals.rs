//! Tests for the Copy-current-log-path and Search-brain-logs modals: palette
//! rows, modal width/wrapping, multi-file selection, live log filtering, and
//! the Logs view's explicit-file loading.

use std::path::PathBuf;

use chrono::{Local, TimeZone as _};

use crate::logging::index::LogFileEntry;
use crate::logging::{ProcessRole, SessionLogFile};
use crate::tui::action::GlobalAction;
use crate::tui::app_actions::log_search_active_paths;
use crate::tui::draw_modals::log_path::log_path_modal_width;
use crate::tui::draw_modals::{draw_log_path, draw_log_search};
use crate::tui::logs_view::{LogKind, LogsView, draw_logs};
use crate::tui::modal_state::{LogCopyStatus, LogPathModalState, LogSearchState};
use crate::tui::overlay::{ModalInput, Overlay, modal_input_target};
use crate::tui::palette::{Command, CommandPaletteState, PaletteContext, shortcut_for};

fn at(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> chrono::DateTime<Local> {
    Local
        .with_ymd_and_hms(year, month, day, hour, minute, second)
        .single()
        .expect("valid local time")
}

fn session_file(path: &str, role: ProcessRole, current: bool) -> SessionLogFile {
    SessionLogFile {
        path: PathBuf::from(path),
        role,
        workspace: "brain".to_owned(),
        started_at: at(2026, 12, 6, 9, 30, 45),
        ended_at: None,
        is_current: current,
    }
}

fn log_entry(
    path: &str,
    role: ProcessRole,
    workspace: &str,
    started: chrono::DateTime<Local>,
    active: bool,
) -> LogFileEntry {
    LogFileEntry {
        path: PathBuf::from(path),
        date: started.date_naive(),
        started_at: started,
        ended_at: if active { None } else { Some(started) },
        active,
        role,
        workspace: workspace.to_owned(),
        pid: Some(4321),
        size_bytes: 2048,
    }
}

fn screen_text(width: u16, height: u16, draw: impl FnOnce(&mut ratatui::Frame)) -> String {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw(frame)).unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect()
}

#[test]
fn the_log_palette_rows_exist_in_the_parent_set_without_shortcuts() {
    let palette = CommandPaletteState::new(&PaletteContext::default());
    let rows: Vec<(String, Command, Option<&str>)> = palette
        .visible()
        .iter()
        .map(|row| (row.label.clone(), row.action, row.shortcut))
        .collect();

    for (label, action) in [
        ("Copy current log path", GlobalAction::CopyCurrentLogPath),
        ("Search brain logs", GlobalAction::SearchBrainLogs),
    ] {
        assert!(
            rows.contains(&(label.to_owned(), Command::Global(action), None)),
            "missing {label}: {rows:?}"
        );
        assert_eq!(shortcut_for(Command::Global(action)), None);
        assert_eq!(action.shortcut(), None);
    }

    // Catalog placement: both follow Show brain logs, copy before search.
    let labels: Vec<&str> = palette
        .visible()
        .iter()
        .map(|row| row.label.as_str())
        .collect();
    let show = labels
        .iter()
        .position(|label| *label == "Show brain logs")
        .unwrap();
    assert_eq!(labels[show + 1], "Copy current log path");
    assert_eq!(labels[show + 2], "Search brain logs");
}

#[test]
fn log_path_modal_width_fits_a_long_path_on_one_line_in_a_wide_terminal() {
    // A 105-char path in a 140-column terminal fits whole: no 70/80 cap.
    let width = log_path_modal_width(140, 105);
    assert!(usize::from(width) >= 105, "width {width} must fit the path");
    assert!(width <= 138, "width {width} stays inside the terminal");
}

#[test]
fn log_path_modal_width_clamps_to_a_narrow_terminal() {
    assert_eq!(log_path_modal_width(60, 105), 58);
    assert_eq!(log_path_modal_width(2, 105), 2);
    assert_eq!(log_path_modal_width(0, 105), 0);
}

#[test]
fn the_log_path_state_selects_the_current_file_and_moves() {
    let mut state = LogPathModalState::new(
        vec![
            session_file("/logs/old.log", ProcessRole::Tui, false),
            session_file("/logs/current.log", ProcessRole::Tui, true),
            session_file("/logs/server.log", ProcessRole::Server, false),
        ],
        LogCopyStatus::Copied {
            detail: "pbcopy".to_owned(),
        },
    );
    assert_eq!(state.selected(), 0, "the current file sorts to the top row");
    assert_eq!(
        state.selected_path(),
        Some(PathBuf::from("/logs/current.log").as_path())
    );
    state.move_down();
    assert_eq!(state.selected(), 1);
    state.move_down();
    assert_eq!(state.selected(), 2);
    state.move_down();
    assert_eq!(state.selected(), 2, "selection clamps at the last row");
    state.move_up();
    assert_eq!(state.selected(), 1);
    assert!(state.select_number(1));
    assert_eq!(state.selected(), 0);
    assert!(!state.select_number(9));
    state.jump_last();
    assert_eq!(state.selected(), 2);
    state.jump_first();
    assert_eq!(state.selected(), 0);
}

#[test]
fn a_single_file_modal_renders_the_full_path_and_honest_status() {
    let path = "/home/tester/.cache/brain/logs/2026-12-06T09-30-45__tui__brain__p4321.log";
    let state = LogPathModalState::new(
        vec![session_file(path, ProcessRole::Tui, true)],
        LogCopyStatus::Copied {
            detail: "pbcopy".to_owned(),
        },
    );
    let screen = screen_text(140, 16, |frame| {
        draw_log_path(frame, &state, frame.area());
    });
    assert!(screen.contains("Copied via pbcopy"), "{screen}");
    assert!(screen.contains(path), "{screen}");
    assert!(screen.contains("09:30:45 - now"), "{screen}");
    assert!(screen.contains("Enter/c: copy"), "{screen}");
    assert!(screen.contains("Esc: close"), "{screen}");

    let failed = LogPathModalState::new(
        vec![session_file(path, ProcessRole::Tui, true)],
        LogCopyStatus::Failed {
            reason: "pbcopy is not available".to_owned(),
        },
    );
    let screen = screen_text(140, 16, |frame| {
        draw_log_path(frame, &failed, frame.area());
    });
    assert!(screen.contains("Could not copy"), "{screen}");
    assert!(screen.contains("pbcopy is not available"), "{screen}");
}

#[test]
fn a_multi_file_modal_badges_the_current_file() {
    let state = LogPathModalState::new(
        vec![
            session_file("/logs/rotated.log", ProcessRole::Tui, false),
            session_file("/logs/current.log", ProcessRole::Tui, true),
        ],
        LogCopyStatus::Copied {
            detail: "OSC 52".to_owned(),
        },
    );
    let screen = screen_text(120, 18, |frame| {
        draw_log_path(frame, &state, frame.area());
    });
    assert!(screen.contains("[current]"), "{screen}");
    assert!(screen.contains("/logs/rotated.log"), "{screen}");
    assert!(screen.contains("/logs/current.log"), "{screen}");
}

#[test]
fn log_search_filters_across_date_role_workspace_and_filename() {
    let today_entry = log_entry(
        "/logs/2026-12-06T09-30-45__tui__brain__p4321.log",
        ProcessRole::Tui,
        "brain",
        at(2026, 12, 6, 9, 30, 45),
        true,
    );
    let server_entry = log_entry(
        "/logs/2026-12-05T08-00-00__server__family__p99.log",
        ProcessRole::Server,
        "family",
        at(2026, 12, 5, 8, 0, 0),
        false,
    );
    let mut state = LogSearchState::new(vec![today_entry, server_entry]);
    assert_eq!(state.filtered_entries().len(), 2);

    // Plain letters edit the filter; they never act as commands.
    for character in "server".chars() {
        state.push_char(character);
    }
    assert_eq!(state.query(), "server");
    let filtered = state.filtered_entries();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].role, ProcessRole::Server);

    state.clear_query();
    assert_eq!(state.filtered_entries().len(), 2);
    for character in "family".chars() {
        state.push_char(character);
    }
    assert_eq!(state.filtered_entries()[0].workspace, "family");

    state.clear_query();
    for character in "2026-12-06".chars() {
        state.push_char(character);
    }
    assert_eq!(state.filtered_entries().len(), 1);
    assert!(state.filtered_entries()[0].active);

    state.clear_query();
    state.move_down();
    assert_eq!(state.selected(), 1);
    assert_eq!(
        state.selected_entry().map(|entry| entry.role),
        Some(ProcessRole::Server)
    );
    state.pop_char();
    assert_eq!(state.query(), "");
}

#[test]
fn the_log_search_modal_renders_rows_path_preview_and_hints() {
    let state = LogSearchState::new(vec![log_entry(
        "/logs/2026-12-06T09-30-45__tui__brain__p4321.log",
        ProcessRole::Tui,
        "brain",
        at(2026, 12, 6, 9, 30, 45),
        true,
    )]);
    let screen = screen_text(120, 20, |frame| {
        draw_log_search(frame, &state, frame.area());
    });
    assert!(screen.contains("> "), "{screen}");
    assert!(screen.contains("2026-12-06"), "{screen}");
    assert!(screen.contains("09:30-now"), "{screen}");
    assert!(screen.contains("[active]"), "{screen}");
    assert!(
        screen.contains("/logs/2026-12-06T09-30-45__tui__brain__p4321.log"),
        "{screen}"
    );
    assert!(screen.contains("Enter: view"), "{screen}");
    assert!(screen.contains("^Y: copy path"), "{screen}");
}

#[test]
fn the_new_overlays_route_to_their_own_modal_inputs() {
    let log_path = Overlay::LogPath(LogPathModalState::new(
        Vec::new(),
        LogCopyStatus::Failed {
            reason: "none".to_owned(),
        },
    ));
    assert_eq!(modal_input_target(Some(&log_path)), ModalInput::LogPath);
    let log_search = Overlay::LogSearch(LogSearchState::new(Vec::new()));
    assert_eq!(modal_input_target(Some(&log_search)), ModalInput::LogSearch);
}

#[test]
fn load_file_shows_the_filename_in_the_logs_title() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp
        .path()
        .join("2026-12-06T09-30-45__tui__brain__p4321.log");
    std::fs::write(&path, "brain start\nhello logs\n").unwrap();
    let mut logs = LogsView::load_file(LogKind::Brain, &path);
    let screen = screen_text(100, 10, |frame| {
        draw_logs(frame, Some(&mut logs), frame.area());
    });
    assert!(
        screen.contains("2026-12-06T09-30-45__tui__brain__p4321.log"),
        "{screen}"
    );
    assert!(screen.contains("hello logs"), "{screen}");
}

#[test]
fn receiver_load_is_bounded_and_keeps_only_receiver_lines() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("run.log");
    let mut contents = String::new();
    for _ in 0..50_000 {
        contents.push_str("unrelated noisy line\n");
    }
    contents.push_str("receiver request handled\n");
    std::fs::write(&path, contents).unwrap();
    let logs = LogsView::load(LogKind::Receiver, Some(&path));
    assert!(
        logs.text.contains("receiver request handled"),
        "{}",
        logs.text
    );
    assert!(!logs.text.contains("unrelated noisy line"), "{}", logs.text);
    // Bounded tail: far below the 50,000-line source.
    assert!(
        logs.text.lines().count() <= 2_005,
        "{}",
        logs.text.lines().count()
    );
}

#[test]
fn log_search_does_not_mark_the_ended_startup_segment_active_after_rotation() {
    let temp = tempfile::tempdir().unwrap();
    let startup = temp
        .path()
        .join("2026-12-06T09-30-45__tui__brain__p4321.log");
    let rotated = temp
        .path()
        .join("2026-12-06T09-30-45__tui__brain__p4321__r002.log");
    std::fs::write(&startup, "startup segment\n").unwrap();
    std::fs::write(&rotated, "rotated segment\n").unwrap();
    let files = vec![
        SessionLogFile {
            path: startup.clone(),
            role: ProcessRole::Tui,
            workspace: "brain".to_owned(),
            started_at: at(2026, 12, 6, 9, 30, 45),
            ended_at: Some(at(2026, 12, 6, 10, 0, 0)),
            is_current: false,
        },
        SessionLogFile {
            path: rotated.clone(),
            role: ProcessRole::Tui,
            workspace: "brain".to_owned(),
            started_at: at(2026, 12, 6, 10, 0, 0),
            ended_at: None,
            is_current: true,
        },
    ];

    // The App context still holds the startup path; the live rotated
    // segment must win so the finished segment is not badged [active].
    let active = log_search_active_paths(files, Some(rotated.clone()), Some(&startup));
    assert!(active.contains(&rotated), "{active:?}");
    assert!(!active.contains(&startup), "{active:?}");
    let entries = crate::logging::index::discover_logs(temp.path(), &active).unwrap();
    let startup_entry = entries
        .iter()
        .find(|entry| entry.path == startup)
        .expect("startup entry");
    assert!(!startup_entry.active, "{startup_entry:?}");
    let rotated_entry = entries
        .iter()
        .find(|entry| entry.path == rotated)
        .expect("rotated entry");
    assert!(rotated_entry.active, "{rotated_entry:?}");

    // With no live session files, the context path still stands in.
    let fallback = log_search_active_paths(Vec::new(), None, Some(&startup));
    assert!(fallback.contains(&startup), "{fallback:?}");
}
