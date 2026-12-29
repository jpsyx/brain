use super::*;

#[test]
fn stopped_manual_tabs_resume_their_saved_conversation_for_every_frontend() {
    for kind in AgentKind::ALL {
        for main in [true, false] {
            let mut fixture = beside_an_owner(kind);
            let app = &mut fixture.app;
            let first = TransportRecording::default();
            let tab = if main {
                app.brain.replace_brain_transport(first.transport());
                app.open_or_focus_brain(None);
                BrainTab::Main
            } else {
                app.brain.replace_manual_transport(first.transport());
                app.start_manual_session(name("Saved"));
                BrainTab::Session(active_additional(app))
            };
            let saved = app
                .services
                .manual_sessions(&interactive_scope(app))
                .unwrap();
            let session = saved[0].agent_session.as_str();
            let _claude = (kind == AgentKind::Claude)
                .then(|| ClaudeTranscript::create(app.context.workspace().root(), session));
            let dir = fixture.temporary.path().join("native-history");
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(
                dir.join(format!("rollout-2026-12-29T00-00-00-{session}.jsonl")),
                "{}\n",
            )
            .unwrap();
            std::fs::write(
                dir.join(crate::agent::pi_session_file_name(
                    "2026-12-29T00-00-00-000Z",
                    session,
                )),
                "{\"type\":\"session\"}\n",
            )
            .unwrap();
            let _codex = (kind == AgentKind::Codex)
                .then(|| crate::agent::override_codex_sessions_dir_for_test(&dir));
            let _pi = (kind == AgentKind::Pi)
                .then(|| crate::agent::override_pi_sessions_dir_for_test(&dir));
            refuse(app, tab);
            tick_until(app, |app| note(app, tab).is_some());
            assert_eq!(first.shutdowns(), 1);
            assert!(
                owned_launches(&fixture.temporary)
                    .iter()
                    .any(|row| row.launch_nonce == "other"
                        && row.native_id.as_deref() == Some("held"))
            );
            let second = TransportRecording::default();
            if main {
                app.brain.replace_brain_transport(second.transport());
            } else {
                app.brain.replace_manual_transport(second.transport());
            }
            press(app, KeyCode::Enter);
            assert_eq!(app.effective_brain_tab(), Some(tab));
            assert_eq!(app.brain.active_phase(tab), Some(AdmissionPhase::Live));
            assert!(
                second.launch_specs()[0].command.contains(session),
                "{kind:?} main={main}"
            );
            assert_eq!(
                app.services
                    .manual_sessions(&interactive_scope(app))
                    .unwrap(),
                saved
            );
        }
    }
}

#[test]
fn record_damage_stops_only_a_refused_switch_for_every_frontend() {
    for kind in AgentKind::ALL {
        let mut fixture = beside_an_owner(kind);
        let app = &mut fixture.app;
        let first = TransportRecording::default();
        app.brain.replace_manual_transport(first.transport());
        app.start_manual_session(name("Saved"));
        let tab = BrainTab::Session(active_additional(app));
        let path = app.context.ownership().unwrap().record_file().path.clone();
        std::fs::write(path, "damaged record").unwrap();
        app.tick_ownership();
        assert_eq!(first.shutdowns(), 0);
        refuse(app, tab);
        tick_until(app, |app| note(app, tab).is_some());
        assert_eq!(first.shutdowns(), 1);
        assert!(
            note(app, tab)
                .unwrap()
                .text
                .contains("could not protect this conversation")
        );
    }
}
