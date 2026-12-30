use super::handle::Ownership;
use super::model::{BindingReceipt, NativeConversation, SessionRole};
use super::recovery::{Reach, Settled};
use super::schema::Record;
use super::service::{Held, RefusalVerdict, Scope};
use super::test_support::{BOOT, Guarded, ended, identity, ownership};
use crate::agent::AgentKind;

fn conversation(id: &str) -> NativeConversation {
    NativeConversation {
        frontend: AgentKind::Codex,
        native_id: id.to_owned(),
    }
}

fn window(home: &tempfile::TempDir, workspace: &str) -> Ownership {
    ownership(home.path(), workspace, true, std::process::id())
}

#[test]
fn startup_recovery_stops_agents_of_its_own_workspace_only() {
    let home = tempfile::tempdir().unwrap();
    let agents = ["brain", "family"].map(|workspace| {
        let dead = ended(home.path(), workspace);
        let mut lease = dead
            .claim(identity(workspace, workspace, SessionRole::Main))
            .unwrap();
        Guarded::start(home.path(), &mut lease, workspace)
    });
    let next = window(&home, "brain");
    let settled = next
        .recover(Reach::StopIdentified, Scope::Workspace)
        .unwrap();
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].1, Settled::Cleared);
    assert!(agents[1].is_running());
    let machine = next.recover(Reach::ClearStopped, Scope::Machine).unwrap();
    assert_eq!(machine[0].1, Settled::StillRunning);
    assert!(agents[1].is_running());
}

#[test]
fn a_dead_tui_protects_its_session_and_tab_but_ours_never_do() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut identity = identity("old", "a", SessionRole::Email);
    identity.instance_id = Some("receiver-1".to_owned());
    let mut lease = dead.claim(identity).unwrap();
    lease.mark_spawning().unwrap();
    let next = window(&home, "brain");
    assert!(next.protects(Held::Session(&conversation("a"))));
    assert!(next.protects(Held::Instance("receiver-1")));
    assert!(!next.protects(Held::Session(&conversation("b"))));
    assert!(!dead.protects(Held::Instance("receiver-1")));
}

#[test]
fn a_fresh_fallback_requires_proof_a_leftover_stopped_and_never_requests_a_stop() {
    use super::decision::Unproven;
    use super::handle::ClaimRefusal;

    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut unknown = dead
        .claim(identity("unknown", "a", SessionRole::Main))
        .unwrap();
    unknown.mark_spawning().unwrap();
    let mut live = dead
        .claim(identity("live", "b", SessionRole::Additional))
        .unwrap();
    let guard = Guarded::start(home.path(), &mut live, "live");
    let _stopped = dead
        .claim(identity("stopped", "c", SessionRole::Skill))
        .unwrap();
    let mine = window(&home, "family");

    assert!(matches!(
        mine.check_fresh_fallback(&conversation("a")),
        Err(ClaimRefusal::Protected {
            why: Unproven::NoProcessRecorded,
            ..
        })
    ));
    assert!(matches!(
        mine.check_fresh_fallback(&conversation("b")),
        Err(ClaimRefusal::Protected { .. })
    ));
    assert!(guard.is_running());
    assert!(!mine.home().guards().stop("live").exists());
    mine.check_fresh_fallback(&conversation("c")).unwrap();
    assert!(mine.protects(Held::Session(&conversation("c"))));
}

#[test]
fn a_refusal_is_checked_against_the_record() {
    let home = tempfile::tempdir().unwrap();
    let (mine, other) = (window(&home, "brain"), window(&home, "family"));
    let mut tab = mine
        .claim(identity("mine", "a", SessionRole::Main))
        .unwrap();
    tab.mark_spawning().unwrap();
    let mut theirs = other
        .claim(identity("theirs", "b", SessionRole::Main))
        .unwrap();
    theirs.mark_spawning().unwrap();
    let judge = |id: &str| mine.judge_refusal("mine", &conversation(id)).unwrap();
    assert_eq!(judge("a"), RefusalVerdict::Ours);
    assert_eq!(judge("c"), RefusalVerdict::FreeNow);
    assert_eq!(
        judge("b"),
        RefusalVerdict::OpenElsewhere {
            workspace: "family".to_owned(),
            title: "theirs tab".to_owned()
        }
    );
    let dead = ended(home.path(), "work");
    std::mem::forget(
        dead.claim(identity("left", "d", SessionRole::Main))
            .unwrap(),
    );
    let mut unknown = dead
        .claim(identity("unknown", "e", SessionRole::Skill))
        .unwrap();
    unknown.mark_spawning().unwrap();
    assert_eq!(judge("d"), RefusalVerdict::LeftBehind);
    assert_eq!(judge("d"), RefusalVerdict::FreeNow);
    assert_eq!(judge("e"), RefusalVerdict::Protected);
}

#[test]
fn maintenance_finishes_an_interrupted_rotation() {
    let home = tempfile::tempdir().unwrap();
    let mine = window(&home, "brain");
    let mut tab = mine.claim(identity("tab", "a", SessionRole::Main)).unwrap();
    tab.mark_spawning().unwrap();
    // The hook claimed the new conversation, then its process ended.
    let mut record = Record::open(home.path(), BOOT).unwrap();
    record.add_claim(&conversation("b"), "tab").unwrap();
    let bound = BindingReceipt {
        tui_id: mine.tui_id(),
        launch_nonce: "tab".to_owned(),
        conversation: conversation("b"),
        revision: record.launch("tab").unwrap().unwrap().launch.revision,
    };
    mine.maintain(|_| Some(bound.clone())).unwrap();
    assert!(record.owner_of(&conversation("a")).unwrap().is_none());
    let owner = record.owner_of(&conversation("b")).unwrap().unwrap();
    assert_eq!(owner.launch.native_id.as_deref(), Some("b"));
}

#[test]
fn leaving_keeps_only_agents_that_would_not_stop() {
    let home = tempfile::tempdir().unwrap();
    let mine = window(&home, "brain");
    let mut main = mine
        .claim(identity("main", "a", SessionRole::Main))
        .unwrap();
    main.mark_spawning().unwrap();
    main.confirm_exit().unwrap();
    let mut stubborn = mine
        .claim(identity("tab", "b", SessionRole::Additional))
        .unwrap();
    stubborn.mark_spawning().unwrap();
    let left = mine.leave().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].launch.launch_nonce, "tab");
    stubborn.confirm_exit().unwrap();
    assert!(mine.leave().unwrap().is_empty());
    let record = Record::open(home.path(), BOOT).unwrap();
    assert_eq!(record.contents().unwrap().tuis, []);
}

#[test]
fn a_renamed_tab_is_shown_under_its_new_title() {
    let home = tempfile::tempdir().unwrap();
    let mine = window(&home, "brain");
    let mut tab = identity("tab", "a", SessionRole::Additional);
    tab.instance_id = Some("tab-1".to_owned());
    let _lease = mine.claim(tab).unwrap();
    window(&home, "family")
        .rename("tab-1", "Not yours")
        .unwrap();
    mine.rename("tab-1", "Taxes").unwrap();
    let record = Record::open(home.path(), BOOT).unwrap();
    assert_eq!(
        record.contents().unwrap().owners[0].launch.tab_title,
        "Taxes"
    );
}

fn takeover_during_agent_probe(home: &tempfile::TempDir) -> Ownership {
    use std::sync::{Arc, Mutex};

    use super::decision::{GroupEvidence, Observed};
    use super::handle::Home;
    use super::model::AgentProcess;
    use super::process::ProcessProbe;
    use super::test_support::{computer, run, tui};

    struct TakeoverProbe(Mutex<Option<Box<dyn FnOnce() + Send>>>);
    impl ProcessProbe for TakeoverProbe {
        fn started(&self, _pid: u32) -> Observed {
            Observed::Missing
        }
        fn group(&self, _pid: u32) -> GroupEvidence {
            let action = self.0.lock().unwrap().take();
            if let Some(action) = action {
                action();
            }
            GroupEvidence::Empty
        }
        fn members(&self, _pid: u32) -> Option<Vec<(u32, String)>> {
            None
        }
    }

    let dead = ended(home.path(), "work");
    let mut old_lease = dead.claim(identity("old", "a", SessionRole::Main)).unwrap();
    run(
        home.path(),
        &mut old_lease,
        "old",
        &AgentProcess {
            pid: 1_999_999_999,
            started: Some("then".to_owned()),
        },
    );
    let other = window(home, "family");
    let home_path = home.path().to_path_buf();
    let probe = Arc::new(TakeoverProbe(Mutex::new(Some(Box::new(move || {
        let mut record = Record::open(&home_path, BOOT).unwrap();
        let rev = record.launch("old").unwrap().unwrap().launch.revision;
        assert!(record.clear("old", rev).unwrap());
        let mut new_lease = other
            .claim(identity("theirs", "a", SessionRole::Main))
            .unwrap();
        new_lease.mark_spawning().unwrap();
        std::mem::forget(new_lease);
    })))));
    Ownership::register(
        Home {
            probe,
            ..computer(home.path())
        },
        tui("brain", true, std::process::id()),
    )
    .unwrap()
}

#[test]
fn a_fresh_fallback_checks_the_new_owner_if_the_claim_changes_during_a_probe() {
    use super::handle::ClaimRefusal;

    let home = tempfile::tempdir().unwrap();
    let mine = takeover_during_agent_probe(&home);
    assert!(matches!(
        mine.check_fresh_fallback(&conversation("a")),
        Err(ClaimRefusal::Open { workspace, title })
            if workspace == "family" && title == "theirs tab"
    ));
}

#[test]
fn judge_refusal_rechecks_when_another_tui_takes_over_during_settlement() {
    let home = tempfile::tempdir().unwrap();
    let mine = takeover_during_agent_probe(&home);
    assert_eq!(
        mine.judge_refusal("mine", &conversation("a")).unwrap(),
        RefusalVerdict::OpenElsewhere {
            workspace: "family".to_owned(),
            title: "theirs tab".to_owned(),
        }
    );
}
