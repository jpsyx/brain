use crate::manual_session::ManualSessionId;
use crate::skill_session::SkillSessionKey;
use crate::state::ReceiverJobId;
use crate::tui::model::{BrainTab, SessionHandle, SessionTabId};
use crate::tui::state::brain::admission::{
    AdmissionError, AdmissionKind, AdmissionPhase, AdmissionRegistry,
};
use crate::tui::state::brain::projection::{project_handles, project_tabs};
use crate::tui::state::shell::selection::{SelectionState, repair};

#[test]
fn empty_and_receiver_only_snapshots_do_not_prepend_main() {
    let mut registry = AdmissionRegistry::new();
    assert!(
        project_handles(&registry).is_empty(),
        "empty admission registry must project zero handles"
    );

    let rx = registry
        .admit_session(
            AdmissionKind::Receiver(ReceiverJobId::from(uuid::Uuid::new_v4())),
            "SMS",
        )
        .expect("admit receiver");
    let handles = project_handles(&registry);
    assert_eq!(
        handles,
        vec![rx],
        "receiver-only snapshot must project only the receiver tab at slot 0 without Main"
    );
}

#[test]
fn main_stays_first_only_when_admitted_and_non_main_keeps_admission_order() {
    let mut registry = AdmissionRegistry::new();
    let first = registry
        .admit_session(AdmissionKind::Manual(ManualSessionId::new()), "Alpha")
        .expect("admit Alpha");
    let second = registry
        .admit_session(AdmissionKind::Skill(SkillSessionKey::DailyTriage), "Triage")
        .expect("admit Triage");
    let main = registry.admit_main("Main").expect("admit Main");

    // Reversed completion: second becomes Live before first.
    registry.mark_live(second).expect("second live");
    registry.mark_live(first).expect("first live");

    let projected = project_tabs(&registry);
    let handles: Vec<SessionHandle> = projected.iter().map(|t| t.handle).collect();
    assert_eq!(handles, vec![main, first, second]);
    assert_eq!(projected[0].phase, AdmissionPhase::Starting);
    assert_eq!(projected[1].phase, AdmissionPhase::Live);
    assert_eq!(projected[2].phase, AdmissionPhase::Live);

    // Detaching Main for background cleanup removes it from projection immediately.
    registry.mark_closing(main).expect("main closing");
    registry.detach_cleanup(main).expect("main detached");
    assert_eq!(project_handles(&registry), vec![first, second]);
    assert_eq!(registry.detached_cleanup(), &[main]);
    assert!(registry.finish_detached_cleanup(main));
    assert!(registry.detached_cleanup().is_empty());
}

#[test]
fn exhaustion_at_both_maxima_and_duplicate_targets_preserve_counters() {
    let mut registry = AdmissionRegistry::new();
    let m1 = ManualSessionId::new();
    let h1 = registry
        .admit_session(AdmissionKind::Manual(m1.clone()), "Alpha")
        .expect("first manual");
    assert_eq!(h1.tab, BrainTab::Session(SessionTabId(1)));
    assert_eq!(h1.generation, 1);

    // Duplicate target fails closed without advancing either counter.
    assert_eq!(
        registry.admit_session(AdmissionKind::Manual(m1), "Alpha dup"),
        Err(AdmissionError::DuplicateTarget)
    );
    assert_eq!(registry.next_generation(), 2);
    assert_eq!(registry.next_tab_id(), 2);

    // Tab-id exhaustion fails closed without advancing generation.
    registry.set_next_tab_id_for_test(u32::MAX);
    assert_eq!(
        registry.admit_session(AdmissionKind::Manual(ManualSessionId::new()), "Overflow"),
        Err(AdmissionError::TabIdExhausted)
    );
    assert_eq!(registry.next_generation(), 2);
    assert_eq!(registry.next_tab_id(), u32::MAX);

    // Generation exhaustion fails closed without advancing tab_id.
    registry.set_next_tab_id_for_test(5);
    registry.set_next_generation_for_test(u64::MAX);
    assert_eq!(
        registry.admit_session(AdmissionKind::Manual(ManualSessionId::new()), "GenOverflow"),
        Err(AdmissionError::GenerationExhausted)
    );
    assert_eq!(registry.next_tab_id(), 5);
    assert_eq!(registry.next_generation(), u64::MAX);
    assert_eq!(
        registry.admit_main("Main"),
        Err(AdmissionError::GenerationExhausted)
    );
}

#[test]
fn selection_repair_covers_right_left_inserts_reopened_main_bulk_and_empty() {
    let main_v1 = SessionHandle {
        tab: BrainTab::Main,
        generation: 1,
    };
    let main_v2 = SessionHandle {
        tab: BrainTab::Main,
        generation: 9,
    };
    let a = SessionHandle {
        tab: BrainTab::Session(SessionTabId(1)),
        generation: 2,
    };
    let b = SessionHandle {
        tab: BrainTab::Session(SessionTabId(2)),
        generation: 3,
    };
    let c = SessionHandle {
        tab: BrainTab::Session(SessionTabId(3)),
        generation: 4,
    };

    // Spec exact case: right neighbor c survives even when Main is inserted ahead.
    assert_eq!(repair(&[a, b, c], &[main_v1, a, c], Some(b)), Some(c));
    // Only-left neighbor survives when rightmost closes.
    assert_eq!(repair(&[a, b, c], &[a, b], Some(c)), Some(b));
    // Only-inserts when none of old survive -> first of new.
    assert_eq!(repair(&[a], &[main_v1, b], Some(a)), Some(main_v1));
    // Insertion ahead of surviving selection keeps selection intact.
    assert_eq!(repair(&[b, c], &[main_v1, a, b, c], Some(b)), Some(b));
    // Same Main tab with a new generation does not match old generation.
    assert_eq!(repair(&[main_v1, a], &[main_v2, a], Some(main_v1)), Some(a));
    // Bulk removal capturing whole old order -> None when empty.
    let mut sel = SelectionState::default();
    assert!(sel.select(b, &[a, b, c]));
    assert_eq!(sel.reconcile(&[a, b, c], &[]), None);
    assert_eq!(sel.selected(), None);
}
