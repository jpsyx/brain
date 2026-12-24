//! Pure unit tests for admission-projected tabs and optional shell selection
//! inside `src/tui/state/` (respecting state aggregate boundaries).

use std::path::Path;

use ratatui::layout::Rect;

use crate::manual_session::ManualSessionId;
use crate::skill_session::SkillSessionKey;
use crate::state::{PanelSide, ReceiverJobId};
use crate::tui::model::{BrainTab, Panel};
use crate::tui::state::{
    AdmissionKind, AdmissionPhase, BrainPanelState, BrainPanelStateInit, ShellState,
};

fn fresh_brain() -> BrainPanelState {
    BrainPanelState::new(BrainPanelStateInit {
        instance: ManualSessionId::new().as_str().to_owned(),
        manual_sessions: Vec::new(),
        interactive_actor: crate::actor::test_actor("tester"),
        configured_skill_sessions: None,
        no_manual_sessions: false,
    })
}

fn fresh_shell() -> ShellState {
    ShellState::new(
        crate::picker::App::new(&[], ""),
        PanelSide::Right,
        Path::new("/brain"),
        false,
    )
}

#[test]
fn empty_brain_has_no_panel_titles_or_selection() {
    let brain = fresh_brain();
    let shell = fresh_shell();

    assert!(!brain.any_panel_visible());
    assert!(brain.tab_titles().is_empty());
    assert!(brain.projected_handles().is_empty());
    assert!(shell.active_brain_tab(&brain.projected_handles()).is_none());
    assert!(
        shell
            .active_brain_tab_index(&brain.projected_handles())
            .is_none()
    );
}

#[test]
fn sole_non_main_admission_occupies_slot_zero_and_main_always_sorts_first() {
    let mut brain = fresh_brain();
    let mut shell = fresh_shell();

    let rx = brain
        .admissions_mut()
        .admit_session(
            AdmissionKind::Receiver(ReceiverJobId::from(uuid::Uuid::new_v4())),
            "Receiver · SMS",
        )
        .unwrap();
    let handles = brain.projected_handles();
    shell.reconcile_brain_tabs(&[], &handles);
    assert!(brain.any_panel_visible());
    assert_eq!(brain.tab_titles(), ["Receiver · SMS"]);
    assert_eq!(shell.active_brain_handle(&handles), Some(rx));
    assert_eq!(shell.active_brain_tab_index(&handles), Some(0));
    assert_eq!(
        shell.focus(),
        Panel::Tasks,
        "reconcile must not steal focus on background insert"
    );

    // Admitting Main later places Main at slot 0 while preserving existing selection on Receiver.
    let old = handles;
    let _main = brain.admissions_mut().admit_main("Brain").unwrap();
    let handles = brain.projected_handles();
    shell.reconcile_brain_tabs(&old, &handles);
    assert_eq!(brain.tab_titles(), ["Brain", "Receiver · SMS"]);
    assert_eq!(shell.active_brain_handle(&handles), Some(rx));
    assert_eq!(shell.active_brain_tab_index(&handles), Some(1));
}

#[test]
fn failed_explicit_launch_restores_saved_selection_only_when_unsuperseded() {
    let mut brain = fresh_brain();
    let mut shell = fresh_shell();

    let main = brain.admissions_mut().admit_main("Brain").unwrap();
    brain.admissions_mut().mark_live(main).unwrap();
    let h1 = brain.projected_handles();
    shell.reconcile_brain_tabs(&[], &h1);
    assert_eq!(shell.focus(), Panel::Tasks);

    // Unsuperseded explicit launch failure restores previous focus (Tasks) and selection (Main).
    let saved_rev = shell.navigation_revision();
    let skill = brain
        .admissions_mut()
        .admit_session(AdmissionKind::Skill(SkillSessionKey::DailyTriage), "Daily Triage")
        .unwrap();
    let h2 = brain.projected_handles();
    assert!(shell.focus_explicit_launch(skill, &h2));
    assert_eq!(shell.focus(), Panel::Brain);
    brain.admissions_mut().remove(skill);
    let h3 = brain.projected_handles();
    shell.restore_after_failed_launch(&h2, &h3, Some(main), Panel::Tasks, saved_rev);
    assert_eq!(shell.active_brain_handle(&h3), Some(main));
    assert_eq!(shell.focus(), Panel::Tasks);

    // User navigation supersedes rollback.
    let saved_rev2 = shell.navigation_revision();
    let skill2 = brain
        .admissions_mut()
        .admit_session(AdmissionKind::Skill(SkillSessionKey::DailyTriage), "Daily Triage")
        .unwrap();
    let h4 = brain.projected_handles();
    assert!(shell.focus_explicit_launch(skill2, &h4));
    assert!(shell.select_brain_tab(BrainTab::Main, &h4)); // bumps navigation_revision & keeps Brain focus
    brain.admissions_mut().remove(skill2);
    let h5 = brain.projected_handles();
    shell.restore_after_failed_launch(&h4, &h5, Some(main), Panel::Tasks, saved_rev2);
    assert_eq!(shell.active_brain_handle(&h5), Some(main));
    assert_eq!(shell.focus(), Panel::Brain);
}

#[test]
fn final_removal_clears_selection_focus_and_brain_rect() {
    let mut brain = fresh_brain();
    let mut shell = fresh_shell();

    let manual = brain
        .admissions_mut()
        .admit_session(AdmissionKind::Manual(ManualSessionId::new()), "Solo")
        .unwrap();
    let h1 = brain.projected_handles();
    assert!(shell.select_brain_handle(manual, &h1));
    shell.record_brain_rect(Some(Rect::new(50, 0, 50, 24)));
    assert_eq!(shell.focus(), Panel::Brain);
    assert_eq!(brain.active_phase(manual.tab), Some(AdmissionPhase::Starting));

    brain.admissions_mut().detach_cleanup(manual);
    let h2 = brain.projected_handles();
    shell.reconcile_brain_tabs(&h1, &h2);
    assert!(h2.is_empty());
    assert!(shell.active_brain_tab(&h2).is_none());
    assert_eq!(shell.focus(), Panel::Tasks);
    assert_eq!(shell.brain_rect(), None);
}
