use brain_sync::client::{ConflictList, RequestArgs, RequestId, RequestKind};
use crossterm::event::KeyCode;

use super::{ConflictReview, ReviewKey, scroll_offset};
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
        ReviewKey::Choose(Choice::restore(&task, task.losers[0].rev))
    );
    let (kind, args) = request(&restore);
    assert_eq!(kind, RequestKind::Restore);
    assert_eq!(args.target.as_ref(), Some(&task.target));
    assert_eq!(args.revision, Some(task.losers[0].rev));
    assert_eq!(args.winner, Some(task.winner.rev));
    assert_eq!(args.losers, Some(vec![task.losers[0].rev]));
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
        ReviewKey::Choose(Choice::restore(&note, revision(0x12)))
    );

    // Esc goes back to the list; d keeps the current version.
    assert_eq!(review.key(KeyCode::Esc), ReviewKey::Stay);
    let dismiss = review.key(KeyCode::Char('d'));
    assert_eq!(dismiss, ReviewKey::Choose(Choice::dismiss(&note)));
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

#[test]
fn a_choice_waits_for_the_runner_and_a_refusal_keeps_the_conflict() {
    let note = file("notes/a.md", 1);
    let task = field();
    let mut review = review(vec![note.clone(), task.clone()]);
    let ReviewKey::Choose(choice) = review.key(KeyCode::Char('r')) else {
        panic!("r restores the only other version");
    };

    review.requested(RequestId(7), choice);

    assert_eq!(review.pending_request(), Some(RequestId(7)));
    assert!(
        review.lines(&chrono::Utc)[0]
            .text
            .contains("waiting for the sync runner"),
        "{:?}",
        review.lines(&chrono::Utc)
    );
    assert_eq!(
        review.key(KeyCode::Char('d')),
        ReviewKey::Stay,
        "one at a time"
    );
    let left = review.settle(Err(
        "the current version of notes/a.md changed since it was reviewed".to_owned(),
    ));
    assert_eq!(left, 2, "a refused choice keeps its conflict");
    assert_eq!(review.pending_request(), None);
    let notice = &review.lines(&chrono::Utc)[0].text;
    assert!(
        notice.starts_with("✗ notes/a.md was not restored"),
        "{notice}"
    );
    assert!(notice.contains("changed since it was reviewed"), "{notice}");

    // The fresh list keeps the selection on the same conflict.
    review.key(KeyCode::Char('j'));
    review.refresh(ConflictList {
        replica: Some(OWN),
        conflicts: vec![note, task.clone()],
    });
    let ReviewKey::Choose(choice) = review.key(KeyCode::Char('d')) else {
        panic!("d keeps the current version");
    };
    assert_eq!(choice.target(), &task.target);
    review.requested(RequestId(8), choice);
    assert_eq!(
        review.settle(Ok(())),
        1,
        "a served choice drops its conflict"
    );
    assert!(
        review.lines(&chrono::Utc)[0]
            .text
            .starts_with("✓ kept the current version of tasks/tasks.csv"),
        "{:?}",
        review.lines(&chrono::Utc)
    );
}

#[test]
fn the_list_scrolls_so_the_selected_row_is_always_shown() {
    let cases = [
        ("fits", 3, 10, 0),
        ("last visible line", 9, 10, 0),
        ("one past the bottom", 10, 10, 1),
        ("far down", 40, 10, 31),
        ("no room", 5, 0, 5),
    ];
    for (name, selected, visible, expected) in cases {
        assert_eq!(scroll_offset(selected, visible), expected, "{name}");
    }

    let many: Vec<brain_sync::Conflict> = (0..40)
        .map(|n| file(&format!("notes/{n:02}.md"), 1))
        .collect();
    let mut review = review(many);
    for _ in 0..39 {
        review.key(KeyCode::Char('j'));
    }
    let lines = review.lines(&chrono::Utc);
    let selected = lines
        .iter()
        .position(|line| line.selected)
        .expect("a selected row");
    assert!(lines[selected].text.starts_with("notes/39.md"));
    let offset = scroll_offset(selected, 10);
    assert!((offset..offset + 10).contains(&selected));
}
