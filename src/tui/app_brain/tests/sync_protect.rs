//! "Protect file from sync" and "Stop protecting file" (plan unit M5.8),
//! with the fake engine of `sync_engine`: each acts on a brain-directory
//! file, asks for one when none is selected, and needs a v2 workspace.

use super::sync_support::v2_app;
use super::*;
use crate::open_target::EditProtection;
use crate::tui::modal_state::FlashKind;
use crate::tui::overlay::Overlay;
use crate::tui::palette::{Command, EntryCommand};

fn note(app: &App) -> std::path::PathBuf {
    let path = app.context.workspace_root().join("projects/atlas/plan.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "# plan\n").unwrap();
    path
}

fn flash(app: &App) -> String {
    match app.status.flash() {
        Some(FlashKind::Info(text) | FlashKind::Error(text)) => text.clone(),
        _ => panic!("expected an info or error flash"),
    }
}

#[test]
fn protecting_a_file_writes_a_lease_and_stopping_removes_it() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let path = note(&app);

    app.run_entry_command(EntryCommand::ProtectFromSync, &path);
    assert_eq!(flash(&app), "✓ protected projects/atlas/plan.md from sync");
    app.run_entry_command(EntryCommand::StopProtecting, &path);
    assert_eq!(flash(&app), "✓ stopped protecting projects/atlas/plan.md");
    app.run_entry_command(EntryCommand::StopProtecting, &path);
    assert_eq!(flash(&app), "projects/atlas/plan.md was not protected");

    assert_eq!(
        engine.0.lock().unwrap().leases,
        [
            ("projects/atlas/plan.md".to_owned(), true),
            ("projects/atlas/plan.md".to_owned(), false),
            ("projects/atlas/plan.md".to_owned(), false),
        ]
    );
}

#[test]
fn with_no_file_selected_the_command_asks_which_file() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _engine) = v2_app(&temporary);
    app.start_sync_engine();
    note(&app);
    app.shell.show_main_view(crate::main_view::MainView::Tasks);

    app.execute_command(Command::Entry(EntryCommand::ProtectFromSync));

    let Some(Overlay::EntryTargetPicker(picker)) = app.overlay.as_ref() else {
        panic!("expected the entry picker");
    };
    assert_eq!(picker.title(), "Protect which file from sync?");
}

#[test]
fn a_legacy_workspace_is_told_protection_needs_the_new_engine() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    let path = note(&app);

    app.run_entry_command(EntryCommand::ProtectFromSync, &path);

    assert!(flash(&app).contains("protocol 2"), "{}", flash(&app));
    assert_eq!(engine.0.lock().unwrap().leases.len(), 0);
}

#[test]
fn a_failed_protect_says_so() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let path = note(&app);
    engine.0.lock().unwrap().failing = true;

    app.run_entry_command(EntryCommand::ProtectFromSync, &path);

    assert!(
        matches!(app.status.flash(), Some(FlashKind::Error(text)) if text.contains("the ledger is locked"))
    );
}

#[test]
fn only_a_v2_workspace_protects_the_files_its_editor_tabs_open() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, _engine) = v2_app(&temporary);
    assert_eq!(app.edit_protection(), None);

    app.start_sync_engine();

    let Some(EditProtection { brain, workspace }) = app.edit_protection() else {
        panic!("a v2 workspace protects its editor tabs");
    };
    assert_eq!(workspace, app.context.workspace().name().as_str());
    assert!(brain.is_absolute(), "{}", brain.display());
}
