//! The conflict review overlay on a v2 workspace (plan unit M5.4 and the
//! M5 review): a choice waits for the runner, and a refusal keeps the
//! conflict and says why.

use brain_sync::client::{RequestArgs, RequestKind, RequestOutcome};

use super::sync_support::{idle_status, tick, v2_app};
use super::*;
use crate::sync::v2::command::conflicts::fixture::field;
use crate::tui::action::GlobalAction;
use crate::tui::modal_state::FlashKind;
use crate::tui::overlay::Overlay;

#[test]
fn reviewing_conflicts_restores_through_the_runner_and_closes_when_done() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    engine.set_status(idle_status());
    let conflict = field();
    engine.0.lock().unwrap().conflicts = vec![conflict.clone()];

    app.execute_global_action(GlobalAction::ReviewSyncConflicts);
    assert!(matches!(app.overlay, Some(Overlay::SyncConflicts(_))));

    crate::tui::sync_conflicts::handle_key(
        &mut app,
        &crossterm::event::KeyEvent::from(KeyCode::Char('r')),
    );

    let submitted = engine.submitted();
    assert_eq!(
        submitted,
        [
            (RequestKind::Discover, RequestArgs::default()),
            (
                RequestKind::Restore,
                RequestArgs {
                    target: Some(conflict.target.clone()),
                    revision: Some(conflict.losers[0].rev),
                    winner: Some(conflict.winner.rev),
                    losers: Some(vec![conflict.losers[0].rev]),
                    field_candidates: Some(Vec::new()),
                    ..RequestArgs::default()
                }
            ),
            (RequestKind::Sync, RequestArgs::default()),
        ]
    );
    tick(&mut app);
    assert!(
        matches!(app.overlay, Some(Overlay::SyncConflicts(_))),
        "nothing is claimed before the runner served the choice"
    );

    engine
        .0
        .lock()
        .unwrap()
        .outcomes
        .insert(1, RequestOutcome::Done);
    tick(&mut app);
    assert!(
        app.overlay.is_none(),
        "the last conflict closes the overlay once served"
    );
}

#[test]
fn a_choice_the_runner_refuses_keeps_the_conflict_and_shows_why() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    engine.set_status(idle_status());
    let conflict = field();
    engine.0.lock().unwrap().conflicts = vec![conflict];
    app.execute_global_action(GlobalAction::ReviewSyncConflicts);
    crate::tui::sync_conflicts::handle_key(
        &mut app,
        &crossterm::event::KeyEvent::from(KeyCode::Char('d')),
    );
    engine.0.lock().unwrap().outcomes.insert(
        1,
        RequestOutcome::Failed(
            "the current version of tasks/tasks.csv changed since it was reviewed".to_owned(),
        ),
    );

    tick(&mut app);

    let Some(Overlay::SyncConflicts(review)) = app.overlay.as_ref() else {
        panic!("the overlay stays open");
    };
    let first = &review.lines(&chrono::Utc)[0].text;
    assert!(
        first.contains("was not dismissed") && first.contains("changed since it was reviewed"),
        "{first}"
    );
    assert_eq!(review.pending_request(), None);
}

#[test]
fn a_legacy_workspace_is_pointed_at_the_legacy_command() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);

    app.execute_global_action(GlobalAction::ReviewSyncConflicts);

    assert!(app.overlay.is_none());
    assert_eq!(engine.kinds().len(), 0);
    assert!(matches!(
        app.status.flash(),
        Some(FlashKind::Info(text)) if text.contains("`brain sync resolve -w family`")
    ));
}
