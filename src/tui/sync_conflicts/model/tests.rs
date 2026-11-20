use brain_sync::client::{ConflictList, RequestArgs, RequestKind};
use crossterm::event::KeyCode;

use super::{ConflictReview, ReviewKey};
use crate::sync::v2::command::conflicts::fixture::{OWN, field, file, revision};
use crate::sync::v2::command::conflicts::select::Choice;

fn review(conflicts: Vec<brain_sync::Conflict>) -> ConflictReview {
    ConflictReview::new(
        "family".to_owned(),
        ConflictList {
            replica: Some(OWN),
            conflicts,
        },
    )
}

fn request(key: &ReviewKey) -> (RequestKind, RequestArgs) {
    match key {
        ReviewKey::Choose(choice) => choice.request(),
        other => panic!("expected a choice, got {other:?}"),
    }
}

#[test]
fn the_conflict_overlay_lists_and_resolves() {
    // Two conflicts: a note with two other versions, and a task field with one.
    let note = file("notes/a.md", 2);
    let task = field();
    let mut review = review(vec![note.clone(), task.clone()]);

    let lines = review.lines(&chrono::Utc);
    assert_eq!(lines[0].text, "2 sync conflicts in family");
    let rows: Vec<_> = lines
        .iter()
        .filter(|line| line.text.contains("other version"))
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].selected && rows[0].text.starts_with("notes/a.md"));
    assert!(rows[1].text.contains("row r1  field priority"));

    // j moves to the task field; r restores its only other version at once.
    assert_eq!(review.key(KeyCode::Char('j')), ReviewKey::Stay);
    let restore = review.key(KeyCode::Char('r'));
    assert_eq!(
        restore,
        ReviewKey::Choose(Choice::Restore(task.target.clone(), task.losers[0].rev))
    );
    let (kind, args) = request(&restore);
    assert_eq!(kind, RequestKind::Restore);
    assert_eq!(args.target.as_ref(), Some(&task.target));
    assert_eq!(args.revision, Some(task.losers[0].rev));
    assert_eq!(review.resolved(&task.target), 1);

    // Back on the note: r with two versions opens the version list instead.
    assert_eq!(review.key(KeyCode::Char('r')), ReviewKey::Stay);
    let versions = review.lines(&chrono::Utc);
    assert_eq!(versions[0].text, "notes/a.md");
    assert!(versions[2].text.starts_with("current"));
    assert!(versions[3].selected);
    // k wraps to the last version, Enter restores it.
    assert_eq!(review.key(KeyCode::Char('k')), ReviewKey::Stay);
    assert_eq!(
        review.key(KeyCode::Enter),
        ReviewKey::Choose(Choice::Restore(note.target.clone(), revision(0x12)))
    );

    // Esc goes back to the list; d keeps the current version.
    assert_eq!(review.key(KeyCode::Esc), ReviewKey::Stay);
    let dismiss = review.key(KeyCode::Char('d'));
    assert_eq!(
        dismiss,
        ReviewKey::Choose(Choice::Dismiss(note.target.clone()))
    );
    let (kind, args) = request(&dismiss);
    assert_eq!(kind, RequestKind::Dismiss);
    assert_eq!(args.target.as_ref(), Some(&note.target));
    assert_eq!(args.revision, None);
    assert_eq!(review.resolved(&note.target), 0);

    // With nothing left the overlay says so, and any closing key closes it.
    assert_eq!(
        review.lines(&chrono::Utc)[0].text,
        "No sync conflicts in family."
    );
    assert_eq!(review.key(KeyCode::Char('j')), ReviewKey::Stay);
    assert_eq!(review.key(KeyCode::Esc), ReviewKey::Close);
}

#[test]
fn escape_closes_the_conflict_list() {
    let mut review = review(vec![file("notes/a.md", 1)]);
    assert_eq!(review.key(KeyCode::Char('q')), ReviewKey::Close);
}
