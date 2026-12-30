use std::io::Write as _;
use std::process::{Command, Stdio};

use super::*;
use crate::tui::state::AdmissionPhase;

#[test]
fn a_live_tab_can_switch_after_palette_clear() {
    switch_after(clear_from_palette);
}

#[test]
fn a_live_tab_can_switch_after_maintenance() {
    switch_after(settle_during_maintenance);
}

fn switch_after(settle: impl Fn(&mut Fixture)) {
    for kind in AgentKind::ALL {
        let mut fixture = Fixture::new(kind);
        let recording = TransportRecording::default();
        let tab = fixture.start_switching_tab(&recording);
        settle(&mut fixture);
        assert_switch_bound(&fixture, tab, &recording.launch_specs()[0], kind);
    }
}

#[test]
fn refusal_left_behind_reaps_before_retrying_the_actual_start_hook() {
    retry_switch(false);
}

#[test]
fn refusal_free_now_reaps_before_retrying_the_actual_start_hook() {
    retry_switch(true);
}

fn retry_switch(released_first: bool) {
    for kind in AgentKind::ALL {
        let mut fixture = Fixture::new(kind);
        let recording = TransportRecording::default();
        let tab = fixture.start_switching_tab(&recording);
        let specs = recording.launch_specs();
        let instance = environment_value(&specs[0], "BRAIN_INSTANCE_ID");
        let previous = fixture
            .app
            .services
            .locked_session_for_instance(instance, &interactive_scope(&fixture.app))
            .unwrap();
        let (dir, _claude) = fixture.history(&previous);
        let _codex = (kind == AgentKind::Codex)
            .then(|| crate::agent::override_codex_sessions_dir_for_test(&dir));
        let _pi =
            (kind == AgentKind::Pi).then(|| crate::agent::override_pi_sessions_dir_for_test(&dir));
        if released_first {
            assert_eq!(
                fixture
                    .mine
                    .home()
                    .release(&Target::parse(kind, TARGET), &mut |_| true)
                    .unwrap(),
                Released::Cleared
            );
        }
        run_start(&specs[0], kind, TARGET);
        let held = crate::ownership::service::Held::Session(
            &crate::ownership::model::NativeConversation {
                frontend: kind,
                native_id: TARGET.into(),
            },
        );
        assert_eq!(fixture.mine.protects(held), !released_first, "{kind:?}");
        let watched = fixture
            .app
            .brain
            .watched_launches()
            .into_iter()
            .find_map(|(found, launch)| (found == tab).then_some(launch))
            .unwrap();
        assert!(
            watched.was_refused(),
            "fixture must enter the real refused-switch path"
        );
        assert!(
            !watched.refusal().unwrap().unavailable,
            "fixture must have a valid ownership grant"
        );
        recovery::tick_until(&mut fixture.app, |app| {
            app.brain.active_phase(tab) == Some(AdmissionPhase::Stopped)
        });
        let note = fixture
            .app
            .brain
            .admissions()
            .find_by_tab(tab)
            .unwrap()
            .note
            .as_ref()
            .unwrap();
        assert!(note.text.contains("free now"), "{}", note.text);
        assert_eq!(
            note.text.contains("left behind"),
            !released_first,
            "{kind:?}: {}",
            note.text
        );
        fixture.assert_freed();
        fixture
            .app
            .brain
            .replace_manual_transport(recording.transport());
        fixture.app.retry_failed_session_command();
        assert_eq!(
            fixture.app.brain.active_phase(tab),
            Some(AdmissionPhase::Live)
        );
        let specs = recording.launch_specs();
        assert_eq!(specs.len(), 2);
        assert!(specs[1].command.contains(&previous));
        assert_switch_bound(&fixture, tab, &specs[1], kind);
    }
}

fn assert_switch_bound(
    fixture: &Fixture,
    tab: BrainTab,
    spec: &crate::agent::LaunchSpec,
    kind: AgentKind,
) {
    run_start(spec, kind, TARGET);
    let watched = fixture
        .app
        .brain
        .watched_launches()
        .into_iter()
        .find_map(|(found, launch)| (found == tab).then_some(launch))
        .unwrap();
    assert!(!watched.was_refused(), "{kind:?}: switch was refused");
    assert_eq!(watched.bound().unwrap().conversation.native_id, TARGET);
    assert_eq!(
        fixture.app.services.locked_session_for_instance(
            environment_value(spec, "BRAIN_INSTANCE_ID"),
            &interactive_scope(&fixture.app)
        ),
        Some(TARGET.into())
    );
    assert_eq!(
        fixture.app.brain.active_phase(tab),
        Some(AdmissionPhase::Live)
    );
    fixture.assert_control();
}

pub(super) fn run_start(spec: &crate::agent::LaunchSpec, kind: AgentKind, session: &str) {
    let payload = if kind == AgentKind::Codex {
        serde_json::json!({"thread_id":session,"source":"resume"})
    } else {
        serde_json::json!({"session_id":session,"source":"resume"})
    };
    let mut child = Command::new("python3")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/agent_session_start_hook.py"))
        .envs(
            spec.environment
                .iter()
                .chain(spec.hooks.values())
                .map(|(key, value)| (key, value)),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
