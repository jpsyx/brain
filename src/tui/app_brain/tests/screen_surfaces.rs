//! Outside text on each surface listed here: a tab in it keeps its column.

use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};

use super::*;
use crate::entry::{Bucket, Entry};
use crate::main_view::MainView;
use crate::sync::v2::command::conflicts::fixture;
use crate::tui::modal_state::{
    AssigneeFilterState, BrainInputState, CaptureNoteState, ConfirmState, FlashKind,
    LinkPickerState, LogCopyStatus, LogPathModalState, LogSearchState, ManualSessionRenameState,
    SessionClosePickerState, SessionRenamePickerState, SyncLogState,
};
use crate::tui::overlay::Overlay;

fn rows(buffer: &Buffer) -> String {
    buffer
        .content
        .chunks(usize::from(buffer.area.width))
        .map(|row| {
            let line: String = row.iter().map(ratatui::buffer::Cell::symbol).collect();
            line + "\n"
        })
        .collect()
}

fn screen(draw: impl FnOnce(&mut ratatui::Frame)) -> String {
    let mut terminal = Terminal::new(TestBackend::new(200, 50)).expect("a terminal");
    terminal.draw(draw).expect("draw");
    rows(terminal.backend().buffer())
}

/// brain's whole screen after `prepare`.
fn brain(prepare: impl FnOnce(&mut App)) -> String {
    let temporary = tempfile::tempdir().expect("a directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    prepare(&mut app);
    screen(|frame| crate::tui::draw::draw(frame, &mut app))
}

fn over(overlay: Overlay) -> String {
    brain(|app| app.overlay = Some(overlay))
}

fn entry(name: &str) -> Entry {
    let path = PathBuf::from("/brain").join(name);
    Entry {
        display: format!("~/brain/{name}"),
        path,
        bucket: Bucket::Projects,
        is_dir: false,
        is_hidden: false,
    }
}

fn tasks_panel() -> String {
    brain(|app| {
        std::fs::write(
            app.context.tasks_csv_path(),
            "task_id,task_name,task_type,status,priority,due_date,hard_deadline,start_date,\
             see_also,notes,project,energy_level,context,estimated_duration,blocked_by,\
             defer_count,created_date,completed_date,last_touched,linear_issue\n\
             T1,name\there,,not_started,p1,,,,see\there,\
             \"note\there\n- item\there `code\there`\",proj\there,,,,,,,,,\n",
        )
        .expect("write tasks");
        app.reload_tasks().expect("reload");
        app.tasks.expand_notes();
        for typed in "name\there".chars() {
            app.tasks.append_query(typed);
        }
    })
}

fn palette_with_typed_tab() -> Overlay {
    let choice = crate::tui::palette::TaskChoice {
        id: "T1".to_owned(),
        label: "choice\there".to_owned(),
        is_habit: false,
    };
    let picker = crate::tui::palette::TaskTargetPicker::new(
        crate::tui::palette::TaskCommand::Start,
        vec![choice],
    );
    Overlay::TaskTargetPicker(picker)
}

fn surfaces() -> Vec<(&'static str, String, Vec<&'static str>)> {
    let mut confirmation = ConfirmState::generate_agenda();
    confirmation.title = "title\there".to_owned();
    confirmation.prompt = "prompt\there".to_owned();
    confirmation.task_label = "label\there".to_owned();
    let link = crate::tui::links::Link {
        label: "link\there".to_owned(),
        url: "url\there".to_owned(),
    };
    let session_log = crate::logging::SessionLogFile {
        path: PathBuf::from("/logs/path\there.log"),
        role: crate::logging::ProcessRole::Tui,
        workspace: "space\there".to_owned(),
        started_at: chrono::Local::now(),
        ended_at: None,
        is_current: true,
    };
    let log_entry = crate::logging::index::LogFileEntry {
        path: PathBuf::from("/logs/found\there.log"),
        date: NaiveDate::from_ymd_opt(2026, 8, 4).expect("a date"),
        started_at: chrono::Local::now(),
        ended_at: None,
        active: false,
        role: crate::logging::ProcessRole::Tui,
        workspace: "space\there".to_owned(),
        pid: Some(1),
        size_bytes: 1,
    };
    let user = crate::tasks::task::AssignmentUser {
        id: crate::users::UserId::parse("member").expect("an id"),
        name: "member\there".to_owned(),
    };
    let conflicts = crate::tui::sync_conflicts::ConflictReview::new(
        "family".to_owned(),
        brain_sync::client::ConflictList {
            replica: None,
            conflicts: vec![fixture::file("file\there.md", 1)],
        },
    );
    vec![
        (
            "tasks panel",
            tasks_panel(),
            vec![
                "name here",
                "note here",
                "item here",
                "code here",
                "proj here",
                "see here",
                "/ name here",
            ],
        ),
        (
            "status line",
            brain(|app| {
                app.status
                    .set_flash(FlashKind::Error("flash\there".to_owned()));
            }),
            vec!["flash here"],
        ),
        (
            "error banner",
            brain(|app| app.status.set_error("error\there".to_owned())),
            vec!["error here"],
        ),
        (
            "logs view",
            brain(|app| {
                app.shell.show_main_view(MainView::Logs);
                let mut logs = crate::tui::logs_view::LogsView::load(
                    crate::tui::logs_view::LogKind::Brain,
                    None,
                );
                logs.text = "log\there\nnext\tline".to_owned();
                app.shell.show_logs(logs);
            }),
            vec!["log here", "next line"],
        ),
        (
            "search",
            brain(|app| {
                app.shell.show_main_view(MainView::BrainSearch);
                app.shell.reload_search_entries(&[entry("found\there.md")]);
            }),
            vec!["found here.md"],
        ),
        (
            "tree",
            brain(|app| {
                app.shell.show_main_view(MainView::BrainSearch);
                let path = app.context.workspace_root().join("leaf\there.md");
                app.shell.show_tree_collapsed(&[Entry {
                    path,
                    ..entry("leaf")
                }]);
            }),
            vec!["leaf here.md"],
        ),
        (
            "entry picker",
            over(Overlay::EntryTargetPicker(
                crate::tui::palette::EntryTargetPicker::new(
                    crate::tui::palette::EntryCommand::Open,
                    crate::picker::App::new(&[entry("pick\there.md")], "pick\there"),
                ),
            )),
            vec!["pick here.md", "› pick here", "'pick here'"],
        ),
        (
            "palette",
            over(palette_with_typed_tab()),
            vec!["choice here"],
        ),
        (
            "share",
            brain(|app| {
                app.open_share_input(Some(std::path::Path::new("/shared/file\there.md")));
                if let Some(Overlay::Share(state)) = app.overlay.as_mut() {
                    state.buffer = "two\tdays".to_owned();
                    state.error = Some("bad\ttime".to_owned());
                }
            }),
            vec!["file here.md", "two days", "bad time"],
        ),
        (
            "confirmation",
            over(Overlay::TaskConfirmation(confirmation)),
            vec!["title here", "prompt here", "label here"],
        ),
        (
            "file confirmation",
            over(Overlay::SearchConfirmation(crate::confirm::Confirm::pdf(
                PathBuf::from("plan\there.md"),
            ))),
            vec!["plan here.md"],
        ),
        (
            "link picker",
            over(Overlay::LinkPicker(LinkPickerState::new(
                "T\t1".to_owned(),
                vec![link],
            ))),
            vec!["T 1", "link here", "url here"],
        ),
        (
            "brain input",
            over(Overlay::BrainInput(BrainInputState {
                buffer: "typed\there".to_owned(),
                about_task: Some("T\t9".to_owned()),
                task_label: Some("about\there".to_owned()),
            })),
            vec!["typed here", "T 9", "about here"],
        ),
        (
            "capture note",
            over(Overlay::CaptureNote(CaptureNoteState {
                buffer: "note\ttitle".to_owned(),
                timestamp: "now".to_owned(),
                error: Some("bad\tname".to_owned()),
            })),
            vec!["note title", "bad name"],
        ),
        (
            "session rename",
            over(Overlay::ManualSessionRename(ManualSessionRenameState {
                buffer: "typed\ttitle".to_owned(),
                error: Some("bad\tname".to_owned()),
                target: crate::tui::model::SessionTabId(1),
                original_title: "old\tname".to_owned(),
            })),
            vec!["typed title", "bad name", "old name"],
        ),
        (
            "close picker",
            over(Overlay::SessionClosePicker(SessionClosePickerState::new(
                vec![crate::tui::state::SessionCloseEntry {
                    target: crate::tui::state::CloseTarget::Waiting(1),
                    slot: Some(2),
                    title: "close\there".to_owned(),
                    warning: None,
                }],
                None,
            ))),
            vec!["close here"],
        ),
        (
            "rename picker",
            over(Overlay::SessionRenamePicker(SessionRenamePickerState::new(
                vec![crate::tui::state::SessionRenameEntry {
                    id: None,
                    title: "rename\there".to_owned(),
                    renameable: true,
                }],
            ))),
            vec!["rename here"],
        ),
        (
            "log path",
            over(Overlay::LogPath(LogPathModalState::new(
                vec![session_log],
                LogCopyStatus::Failed {
                    reason: "no\tboard".to_owned(),
                },
            ))),
            vec!["path here.log", "no board"],
        ),
        (
            "log search",
            over(Overlay::LogSearch(LogSearchState {
                query: "found\there".to_owned(),
                feedback: Some("copy\tfailed".to_owned()),
                ..LogSearchState::new(vec![log_entry])
            })),
            vec![
                "> found here",
                "space here",
                "found here.log",
                "copy failed",
            ],
        ),
        (
            "sync log",
            screen(|frame| {
                let state = SyncLogState { scroll: 0 };
                let body = vec!["sync\there".to_owned()];
                crate::tui::draw_sync_log::draw_sync_log(frame, &state, body, frame.area());
            }),
            vec!["sync here"],
        ),
        (
            "conflicts",
            over(Overlay::SyncConflicts(conflicts)),
            vec!["file here.md"],
        ),
        (
            "assignee filter",
            over(Overlay::AssigneeFilter(AssigneeFilterState::new(
                &[user],
                None,
            ))),
            vec!["member here"],
        ),
    ]
}

#[test]
fn a_tab_keeps_its_column_on_each_listed_surface() {
    let missing: Vec<String> = surfaces()
        .into_iter()
        .flat_map(|(surface, screen, expected)| {
            expected
                .into_iter()
                .filter(|text| !screen.contains(text))
                .map(|text| format!("{surface}: {text:?}"))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(missing.is_empty(), "{missing:#?}");
}
