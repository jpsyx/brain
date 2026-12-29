use super::*;

#[test]
fn ownership_privacy_hides_titles_in_launch_logs() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let (ctrl, _, workspace, actor) = controller();
    let mut ctrl = ctrl.with_ownership(Some(mine));
    let launch = request(workspace, actor, resume("a"))
        .with_session_role(SessionRole::Main, "PRIVATE-TAB-TITLE");
    ctrl.launch(&launch).unwrap();
    let logs = crate::logging::capture_logs(|| {
        let (_, result) = start(
            &owner(&home, "family"),
            child_transport(true),
            SessionRole::Main,
            resume("a"),
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("PRIVATE-TAB-TITLE")
        );
    });
    ctrl.shutdown().unwrap();
    assert!(
        !logs.iter().any(|line| line.contains("PRIVATE-TAB-TITLE")),
        "{logs:?}"
    );
}

#[test]
fn ownership_privacy_hides_full_release_ids_in_launch_logs() {
    use crate::ownership::{
        decision::{GroupEvidence, Observed},
        process::ProcessProbe,
    };
    struct UnknownGroup;
    impl ProcessProbe for UnknownGroup {
        fn group(&self, _: u32) -> GroupEvidence {
            GroupEvidence::Unreadable
        }
        fn started(&self, _: u32) -> Observed {
            Observed::Missing
        }
        fn members(&self, _: u32) -> Option<Vec<(u32, String)>> {
            None
        }
    }
    let home = tempfile::tempdir().unwrap();
    let mut computer = owned::computer(home.path());
    computer.probe = Arc::new(UnknownGroup);
    let old = Ownership::register(computer.clone(), owned::tui("brain", false, 999_998)).unwrap();
    let viewer =
        Ownership::register(computer, owned::tui("family", true, std::process::id())).unwrap();
    let id = "abcde123-4567-4444-a222-012345678abc";
    let mut intent = owned::identity("private-probe", id, SessionRole::Main);
    intent.frontend = AgentKind::Claude;
    let mut lease = old.claim(intent).unwrap();
    lease.mark_spawning().unwrap();
    lease.mark_running(999_999).unwrap();
    let logs = crate::logging::capture_logs(|| {
        let (_, result) = start(
            &viewer,
            child_transport(true),
            SessionRole::Main,
            resume(id),
        );
        assert!(result.unwrap_err().to_string().contains(id));
    });
    assert!(!logs.iter().any(|line| line.contains(id)), "{logs:?}");
}
