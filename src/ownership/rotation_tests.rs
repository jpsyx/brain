//! Receipt evidence must survive both delayed reads and interrupted hook writes.

use super::model::{BindingReceipt, NativeConversation, SessionRole, TuiId};
use super::schema::Record;
use super::test_support::{BOOT, identity, ownership};
use crate::agent::AgentKind;

fn conversation(id: &str) -> NativeConversation {
    NativeConversation {
        frontend: AgentKind::Codex,
        native_id: id.to_owned(),
    }
}

fn receipt(record: &Record, id: &str) -> BindingReceipt {
    let launch = record.launch("tab").unwrap().unwrap().launch;
    BindingReceipt {
        tui_id: launch.tui_id,
        launch_nonce: launch.launch_nonce,
        conversation: conversation(id),
        revision: launch.revision,
    }
}

fn rotate_and_reclaim(record: &mut Record) {
    record.add_claim(&conversation("b"), "tab").unwrap();
    let snapshot = record.launch("tab").unwrap().unwrap().launch;
    assert!(
        record
            .settle_rotation(snapshot.tui_id, &snapshot, &receipt(record, "b"))
            .unwrap()
    );
    // Task 8's skill path binds before publishing the new receipt. An old receipt
    // can still be on disk when the previous ID is claimed again.
    record.add_claim(&conversation("a"), "tab").unwrap();
}

fn assert_current_claim_retained(record: &Record) {
    let owner = record.owner_of(&conversation("b")).unwrap();
    assert!(
        owner.is_some(),
        "stale receipt freed the current conversation"
    );
    assert_eq!(owner.unwrap().launch.native_id.as_deref(), Some("b"));
    assert!(record.owner_of(&conversation("a")).unwrap().is_some());
}

#[test]
fn maintenance_never_settles_another_tuis_launch() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let other = ownership(home.path(), "family", true, std::process::id());
    let mut tab = mine.claim(identity("tab", "a", SessionRole::Main)).unwrap();
    tab.mark_spawning().unwrap();
    let mut record = Record::open(home.path(), BOOT).unwrap();
    record.add_claim(&conversation("b"), "tab").unwrap();
    let bound = receipt(&record, "b");

    other.maintain(|_| Some(bound.clone())).unwrap();

    assert!(record.owner_of(&conversation("a")).unwrap().is_some());
    assert_eq!(
        record
            .launch("tab")
            .unwrap()
            .unwrap()
            .launch
            .native_id
            .as_deref(),
        Some("a")
    );
}

#[test]
fn maintenance_rejects_a_receipt_already_stale_before_its_snapshot() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut tab = mine.claim(identity("tab", "a", SessionRole::Main)).unwrap();
    tab.mark_spawning().unwrap();
    let mut record = Record::open(home.path(), BOOT).unwrap();
    let old = receipt(&record, "a");
    rotate_and_reclaim(&mut record);

    mine.maintain(|_| Some(old.clone())).unwrap();

    assert_current_claim_retained(&record);
}

#[test]
fn maintenance_rejects_rotation_during_the_receipt_read() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut tab = mine.claim(identity("tab", "a", SessionRole::Main)).unwrap();
    tab.mark_spawning().unwrap();
    let mut record = Record::open(home.path(), BOOT).unwrap();
    let old = receipt(&record, "a");

    mine.maintain(|_| {
        rotate_and_reclaim(&mut record);
        Some(old.clone())
    })
    .unwrap();

    assert_current_claim_retained(&record);
}

#[test]
fn a_new_claim_attempt_invalidates_an_unfinished_binding_receipt() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut tab = mine.claim(identity("tab", "a", SessionRole::Main)).unwrap();
    tab.mark_spawning().unwrap();
    let mut record = Record::open(home.path(), BOOT).unwrap();
    record.add_claim(&conversation("b"), "tab").unwrap();
    let unfinished = receipt(&record, "b");
    // A hook can attempt a binding even when this launch already holds its ID.
    record.add_claim(&conversation("a"), "tab").unwrap();

    mine.maintain(|_| Some(unfinished.clone())).unwrap();

    assert!(record.owner_of(&conversation("a")).unwrap().is_some());
    assert_eq!(
        record
            .launch("tab")
            .unwrap()
            .unwrap()
            .launch
            .native_id
            .as_deref(),
        Some("a")
    );
}

#[test]
fn a_receipt_for_another_tui_cannot_settle_our_launch() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut tab = mine.claim(identity("tab", "a", SessionRole::Main)).unwrap();
    tab.mark_spawning().unwrap();
    let mut record = Record::open(home.path(), BOOT).unwrap();
    record.add_claim(&conversation("b"), "tab").unwrap();
    let mut wrong = receipt(&record, "b");
    wrong.tui_id = TuiId::new();

    mine.maintain(|_| Some(wrong.clone())).unwrap();

    assert!(record.owner_of(&conversation("a")).unwrap().is_some());
}

#[test]
fn maintenance_takes_its_snapshot_before_reading_a_new_receipt() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut tab = mine.claim(identity("tab", "a", SessionRole::Main)).unwrap();
    tab.mark_spawning().unwrap();
    let mut record = Record::open(home.path(), BOOT).unwrap();
    record.add_claim(&conversation("b"), "tab").unwrap();

    mine.maintain(|nonce| {
        assert_eq!(nonce, "tab");
        record.add_claim(&conversation("b"), nonce).unwrap();
        Some(receipt(&record, "b"))
    })
    .unwrap();

    assert!(record.owner_of(&conversation("a")).unwrap().is_some());
}

#[test]
fn store_settlement_requires_the_owning_tui_even_with_valid_receipt_evidence() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut tab = mine.claim(identity("tab", "a", SessionRole::Main)).unwrap();
    tab.mark_spawning().unwrap();
    let mut record = Record::open(home.path(), BOOT).unwrap();
    record.add_claim(&conversation("b"), "tab").unwrap();
    let snapshot = record.launch("tab").unwrap().unwrap().launch;

    assert!(
        !record
            .settle_rotation(TuiId::new(), &snapshot, &receipt(&record, "b"))
            .unwrap()
    );
    assert!(record.owner_of(&conversation("a")).unwrap().is_some());
}
