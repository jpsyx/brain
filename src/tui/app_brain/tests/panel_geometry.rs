use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};

use super::*;
use crate::main_view::MainView;
use crate::manual_session::ManualSessionName;
use crate::tui::action::GlobalAction;
use crate::tui::draw::draw;
use crate::tui::event_loop::update_application;
use crate::tui::logs_view::LogKind;
use crate::tui::modal_state::{FlashKind, HelpState};
use crate::tui::overlay::Overlay;
use crate::tui::state::BrainDirView;

#[derive(Clone, Default)]
struct ResizeRecordingTransport {
    resizes: Arc<Mutex<Vec<(u16, u16)>>>,
    scrolls: Arc<Mutex<Vec<isize>>>,
}

impl ResizeRecordingTransport {
    fn resizes(&self) -> Vec<(u16, u16)> {
        self.resizes.lock().expect("resizes").clone()
    }

    fn scrolls(&self) -> Vec<isize> {
        self.scrolls.lock().expect("scrolls").clone()
    }
}

impl AgentTransport for ResizeRecordingTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn resize(&mut self, rows: u16, cols: u16) {
        self.resizes.lock().expect("resizes").push((rows, cols));
    }

    fn scroll_up(&mut self, rows: usize) {
        self.scrolls
            .lock()
            .expect("scrolls")
            .push(isize::try_from(rows).unwrap_or(isize::MAX));
    }

    fn scroll_down(&mut self, rows: usize) {
        self.scrolls
            .lock()
            .expect("scrolls")
            .push(-isize::try_from(rows).unwrap_or(isize::MAX));
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        true
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        Ok(())
    }
}

fn seed_tasks_and_notes(app: &mut App) {
    let tasks_csv = app.context.tasks_csv_path().to_path_buf();
    std::fs::write(
        &tasks_csv,
        "task_uuid,task_id,task_name,task_type,status,priority,due_date,hard_deadline,start_date,assigned_to,system_key,see_also,notes,project,energy_level,context,estimated_duration,blocked_by,defer_count,created_date,completed_date,last_touched,linear_issue\n\
         00000000-0000-0000-0000-000000000001,T1,Alpha task,task,not_started,p1,2026-08-04,false,,pablo,,,,,,,,,,2026-08-01,,,\n\
         00000000-0000-0000-0000-000000000002,T2,Beta task,task,not_started,p2,2026-08-04,false,,pablo,,,,,,,,,,2026-08-01,,,\n\
         00000000-0000-0000-0000-000000000003,T3,Gamma task,task,not_started,p3,2026-08-04,false,,pablo,,,,,,,,,,2026-08-01,,,\n",
    )
    .expect("write tasks.csv");
    let habits_csv = tasks_csv.with_file_name("habits.csv");
    std::fs::write(
        &habits_csv,
        "task_uuid,task_id,task_name,status,due_date,recur_interval,recur_unit,created_date,completed_date,last_touched,assigned_to,system_key,priority,hard_deadline,see_also,notes,project,energy_level,context,estimated_duration,ideal_time\n\
         00000000-0000-0000-0000-000000000011,H1,Daily stretch,not_started,2026-08-04,1,days,2026-08-01,,,pablo,,p2,false,,,,,,,\n",
    )
    .expect("write habits.csv");
    let inbox = app
        .context
        .workspace_root()
        .join(crate::entry::Bucket::Capture.dir_name());
    std::fs::create_dir_all(&inbox).expect("create inbox");
    for name in ["alpha.md", "beta.md", "gamma.md", "delta.md"] {
        std::fs::write(inbox.join(name), format!("# {name}\n")).expect("write note");
    }
    app.reload_tasks().expect("reload tasks");
    app.search_refresh();
}

#[test]
fn mouse_wheel_and_half_page_route_to_search_and_logs_without_driving_tasks() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    seed_tasks_and_notes(&mut app);

    let backend = TestBackend::new(120, 32);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal.draw(|f| draw(f, &mut app)).expect("draw tasks");
    let selected_task_before = app.tasks.selected_identity();
    assert!(selected_task_before.is_some());

    // Switch to BrainSearch list view and wheel down: Search moves, Tasks does NOT move.
    app.execute_global_action(GlobalAction::ShowBrainSearch);
    terminal.draw(|f| draw(f, &mut app)).expect("draw search");
    let search_before = app.shell.selected_search_path();
    assert!(search_before.is_some(), "seeded search must have entries");
    let wheel_down = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 10,
        row: 10,
        modifiers: KeyModifiers::NONE,
    });
    update_application(&mut app, &wheel_down);
    assert_ne!(
        app.shell.selected_search_path(),
        search_before,
        "wheel over Search must move Search selection"
    );
    assert_eq!(
        app.tasks.selected_identity(),
        selected_task_before,
        "wheel over Search must never drive Tasks behind it"
    );

    // Switch to Tree view and wheel down: Tree moves, Tasks does NOT move.
    app.open_file_explorer();
    assert_eq!(app.shell.brain_dir_view(), BrainDirView::Tree);
    terminal.draw(|f| draw(f, &mut app)).expect("draw tree");
    update_application(&mut app, &wheel_down);
    assert_eq!(
        app.tasks.selected_identity(),
        selected_task_before,
        "wheel over Tree must never drive Tasks behind it"
    );

    // Switch to Logs view with multi-line log and scroll up with Alt+U and wheel.
    let mut lines = String::new();
    for i in 0..80 {
        let _ = writeln!(lines, "2026-12-19T00:00:{i:02}Z line {i}");
    }
    app.shell.show_logs(crate::tui::logs_view::LogsView {
        kind: LogKind::Brain,
        text: lines,
        scroll: u16::MAX,
    });
    assert_eq!(app.shell.main_view(), MainView::Logs);
    terminal.draw(|f| draw(f, &mut app)).expect("draw logs");
    let scroll_at_bottom = app.shell.logs_view().expect("logs").scroll;
    assert!(scroll_at_bottom > 0);

    let wheel_up = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 10,
        row: 10,
        modifiers: KeyModifiers::NONE,
    });
    update_application(&mut app, &wheel_up);
    assert!(
        app.shell.logs_view().expect("logs").scroll < scroll_at_bottom,
        "wheel over Logs must scroll Logs"
    );
    let after_wheel = app.shell.logs_view().expect("logs").scroll;
    app.scroll_focused_half_page(true);
    assert!(
        app.shell.logs_view().expect("logs").scroll < after_wheel,
        "Alt+U in Logs must scroll Logs rather than Tasks"
    );
    assert_eq!(
        app.tasks.selected_identity(),
        selected_task_before,
        "scrolling Logs must never drive Tasks behind it"
    );
}

#[test]
fn resize_suppresses_zero_size_pty_and_remeasures_hidden_tab_on_select() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);

    let first_transport = ResizeRecordingTransport::default();
    app.brain
        .replace_manual_transport(Box::new(first_transport.clone()));
    app.start_manual_session(ManualSessionName::parse("First", &[]).unwrap());

    let second_transport = ResizeRecordingTransport::default();
    app.brain
        .replace_manual_transport(Box::new(second_transport.clone()));
    app.start_manual_session(ManualSessionName::parse("Second", &[]).unwrap());

    // Resize 120x32 -> 1x1 -> 0x0 -> 100x30 via real Event::Resize events.
    update_application(&mut app, &Event::Resize(120, 32));
    update_application(&mut app, &Event::Resize(1, 1));
    update_application(&mut app, &Event::Resize(0, 0));
    update_application(&mut app, &Event::Resize(100, 30));

    let second_sizes = second_transport.resizes();
    assert!(
        !second_sizes.is_empty(),
        "visible tab must receive non-zero resize on Event::Resize"
    );
    assert!(
        second_sizes.iter().all(|&(r, c)| r > 0 && c > 0),
        "zero-size PTY resizes must be suppressed: {second_sizes:?}"
    );
    let last_second = *second_sizes.last().expect("last resize");

    // Selecting the hidden first tab must immediately remeasure it to the new 100x30 inner area.
    assert!(app.select_brain_tab_slot(0));
    let first_sizes = first_transport.resizes();
    assert_eq!(
        first_sizes.last().copied(),
        Some(last_second),
        "selecting a hidden tab after resize must remeasure its PTY"
    );
}

#[test]
fn replace_rows_preserves_selected_task_id_across_reorder_and_clamps_on_delete() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    seed_tasks_and_notes(&mut app);

    app.tasks.select_next(1);
    let selected_before = app.tasks.selected_identity().expect("selected task");
    assert_eq!(selected_before.0, "T2");

    // Reorder rows in tasks.csv so T2 moves to index 2.
    let tasks_csv = app.context.tasks_csv_path().to_path_buf();
    std::fs::write(
        &tasks_csv,
        "task_uuid,task_id,task_name,task_type,status,priority,due_date,hard_deadline,start_date,assigned_to,system_key,see_also,notes,project,energy_level,context,estimated_duration,blocked_by,defer_count,created_date,completed_date,last_touched,linear_issue\n\
         00000000-0000-0000-0000-000000000003,T3,Gamma task,task,not_started,p1,2026-08-04,false,,pablo,,,,,,,,,,2026-08-01,,,\n\
         00000000-0000-0000-0000-000000000001,T1,Alpha task,task,not_started,p2,2026-08-04,false,,pablo,,,,,,,,,,2026-08-01,,,\n\
         00000000-0000-0000-0000-000000000002,T2,Beta task,task,not_started,p3,2026-08-04,false,,pablo,,,,,,,,,,2026-08-01,,,\n",
    )
    .expect("rewrite reordered tasks.csv");
    app.reload_tasks().expect("reload reordered tasks");
    assert_eq!(
        app.tasks.selected_identity(),
        Some(selected_before),
        "replace_rows must reconcile stable task ID across reordered rows"
    );

    // Delete T2 and reload: selection clamps cleanly without panicking.
    std::fs::write(
        &tasks_csv,
        "task_uuid,task_id,task_name,task_type,status,priority,due_date,hard_deadline,start_date,assigned_to,system_key,see_also,notes,project,energy_level,context,estimated_duration,blocked_by,defer_count,created_date,completed_date,last_touched,linear_issue\n\
         00000000-0000-0000-0000-000000000003,T3,Gamma task,task,not_started,p1,2026-08-04,false,,pablo,,,,,,,,,,2026-08-01,,,\n",
    )
    .expect("rewrite reduced tasks.csv");
    app.reload_tasks().expect("reload after delete");
    assert_eq!(
        app.tasks.selected_identity().map(|(id, _)| id),
        Some("T3".to_owned())
    );
}

#[test]
fn side_toggle_works_when_empty_and_clears_brain_rect_on_last_tab_close() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    seed_tasks_and_notes(&mut app);
    let selected_before = app.tasks.selected_identity();
    let path_before = app.shell.selected_search_path();

    assert!(!app.brain.any_panel_visible());
    let initial_side = app.shell.panel_side();
    app.execute_global_action(GlobalAction::ToggleLayout);
    assert_ne!(
        app.shell.panel_side(),
        initial_side,
        "side toggle must work when 0 sessions are open"
    );

    let transport = ResizeRecordingTransport::default();
    app.brain
        .replace_manual_transport(Box::new(transport.clone()));
    app.start_manual_session(ManualSessionName::parse("Solo", &[]).unwrap());
    let Some(BrainTab::Session(solo_id)) = app.effective_brain_tab() else {
        panic!("expected Solo tab");
    };

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal.draw(|f| draw(f, &mut app)).expect("draw split");
    let brain_rect = app.shell.brain_rect().expect("brain rect on left");
    assert_eq!(brain_rect.x, 0, "toggled Left side must place brain at x=0");

    // Hover wheel over brain panel scrolls the transport; overlay blocks wheel.
    let brain_wheel = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: brain_rect.x + 2,
        row: brain_rect.y + 4,
        modifiers: KeyModifiers::NONE,
    });
    update_application(&mut app, &brain_wheel);
    assert_eq!(transport.scrolls(), vec![3]);
    app.overlay = Some(Overlay::Help(HelpState { scroll: 0 }));
    update_application(&mut app, &brain_wheel);
    assert_eq!(
        transport.scrolls(),
        vec![3],
        "captive overlay must block mouse wheel"
    );
    app.overlay = None;

    // Close the last tab: brain_rect clears, focus returns to Tasks, selections survive.
    app.close_manual_session(solo_id);
    assert_eq!(app.shell.brain_rect(), None);
    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert_eq!(app.tasks.selected_identity(), selected_before);
    assert_eq!(app.shell.selected_search_path(), path_before);

    // Draw full-width after close and verify global persistent error stays visible on every view.
    app.status
        .set_error("Persistent layout test error".to_owned());
    for action in [
        GlobalAction::ShowTasks,
        GlobalAction::ShowBrainSearch,
        GlobalAction::ShowBrainLogs,
    ] {
        app.execute_global_action(action);
        terminal.draw(|f| draw(f, &mut app)).expect("draw view");
        let buf = terminal.backend().buffer();
        let all_text: String = buf
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert!(
            all_text.contains("Persistent layout test error"),
            "global persistent error must stay visible across every main view"
        );
    }

    // Pressing Esc dismisses persistent error cleanly.
    let esc = Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    update_application(&mut app, &esc);
    assert!(app.status.error().is_none());
    let _ = FlashKind::Info(String::new());
}
