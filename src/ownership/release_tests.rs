use super::model::{AgentProcess, NativeConversation, SessionRole};
use super::release::{Reason, Released, Target};
use super::schema::{Record, record_path};
use super::test_support::{Agent, BOOT, Guarded, computer, ended, identity, ownership, run};
use crate::agent::AgentKind;

fn try_release(home: &tempfile::TempDir, id: &str, stop: bool) -> Released {
    let target = Target::parse(AgentKind::Codex, id);
    computer(home.path())
        .release(&target, &mut |_| stop)
        .unwrap()
}

#[test]
fn nothing_is_created_or_changed_when_there_is_nothing_to_clear() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(try_release(&home, "a", true), Released::NothingThere);
    assert!(!record_path(home.path(), BOOT).exists());
}

#[test]
fn a_live_owner_is_named_and_kept() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let _lease = live.claim(identity("one", "a", SessionRole::Main)).unwrap();
    let before = std::fs::read(record_path(home.path(), BOOT)).unwrap();
    let refused = try_release(&home, "a", true);
    assert!(matches!(&refused, Released::InUse { workspace, .. } if workspace == "brain"));
    assert_eq!(refused.exit_code(), 1);
    assert_eq!(
        std::fs::read(record_path(home.path(), BOOT)).unwrap(),
        before
    );
}

#[test]
fn a_running_agent_is_stopped_only_after_a_yes() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut lease = dead.claim(identity("one", "a", SessionRole::Main)).unwrap();
    let agent = Guarded::start(home.path(), &mut lease, "one");
    assert_eq!(try_release(&home, "a", false), Released::Declined);
    assert!(agent.is_running());
    assert_eq!(try_release(&home, "a", true), Released::Cleared);
    assert_eq!(try_release(&home, "a", true), Released::NothingThere);
}

#[test]
fn an_unknown_process_needs_a_restart_and_remaining_children_are_listed() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut unnamed = identity("0123456789", "", SessionRole::Skill);
    unnamed.native_id = None;
    dead.claim(unnamed).unwrap().mark_spawning().unwrap();
    assert_eq!(
        try_release(&home, "launch:01234567", true),
        Released::NeedsRestart
    );
    assert_eq!(try_release(&home, "launch:0", true), Released::NothingThere);

    let mut parent = Agent::start("sleep 600 >/dev/null & echo ready");
    parent.wait_until_ready();
    let mut lease = dead.claim(identity("two", "b", SessionRole::Main)).unwrap();
    let process = AgentProcess {
        pid: parent.pid(),
        started: Some("then".to_owned()),
    };
    run(home.path(), &mut lease, "two", &process);
    parent.0.wait().unwrap();
    let refused = try_release(&home, "b", true);
    assert!(refused.message().contains("sleep ("), "{refused:?}");

    let expected = [
        ("codex launch:01234567", Reason::RestartNeeded),
        ("codex b", Reason::ProcessesRemain),
    ];
    for left in [
        computer(home.path()).stuck().unwrap(),
        computer(home.path()).clear_all().unwrap(),
    ] {
        let left = left
            .iter()
            .map(|session| (session.address.as_str(), session.reason))
            .collect::<Vec<_>>();
        assert_eq!(left, expected);
    }
}

#[test]
fn clearing_everything_stops_what_is_identified_and_leaves_live_tuis_alone() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(computer(home.path()).clear_all().unwrap(), []);
    assert!(!record_path(home.path(), BOOT).exists());

    let live = ownership(home.path(), "brain", true, std::process::id());
    let _lease = live.claim(identity("one", "a", SessionRole::Main)).unwrap();
    let dead = ended(home.path(), "family");
    let mut lease = dead.claim(identity("two", "b", SessionRole::Main)).unwrap();
    let agent = Guarded::start(home.path(), &mut lease, "two");
    assert_eq!(computer(home.path()).clear_all().unwrap(), []);
    assert!(!agent.is_running());
    let record = Record::open(home.path(), BOOT).unwrap();
    let owners = record.contents().unwrap().owners;
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].launch.native_id.as_deref(), Some("a"));
}

#[test]
fn ambiguous_launch_prefix_refuses_to_guess() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    for nonce in ["01234567aa", "01234567bb"] {
        let mut launch = identity(nonce, "", SessionRole::Skill);
        launch.native_id = None;
        std::mem::forget(dead.claim(launch).unwrap());
    }
    assert_eq!(
        try_release(&home, "launch:01234567", true),
        Released::NothingThere
    );
    let record = Record::open(home.path(), BOOT).unwrap();
    assert_eq!(record.contents().unwrap().owners.len(), 2);
    assert_eq!(
        try_release(&home, "launch:01234567aa", true),
        Released::Cleared
    );
    assert_eq!(record.contents().unwrap().owners.len(), 1);
    assert_eq!(
        record.contents().unwrap().owners[0].launch.launch_nonce,
        "01234567bb"
    );
}

#[test]
fn stuck_launches_keep_exact_targets_when_display_prefixes_collide() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    for nonce in ["01234567aa", "01234567bb"] {
        let mut launch = identity(nonce, "", SessionRole::Skill);
        launch.native_id = None;
        dead.claim(launch).unwrap().mark_spawning().unwrap();
    }
    let host = computer(home.path());
    let stuck = host.stuck().unwrap();
    assert_eq!(stuck.len(), 2);
    for (session, nonce) in stuck.iter().zip(["01234567aa", "01234567bb"]) {
        assert_eq!(
            session.target,
            Target::Launch {
                frontend: AgentKind::Codex,
                nonce: nonce.to_owned(),
            }
        );
        assert_eq!(session.address, "codex launch:01234567");
        assert_eq!(
            host.release(&session.target, &mut |_| panic!("no process was recorded"))
                .unwrap(),
            Released::NeedsRestart
        );
    }
}

#[test]
fn stuck_native_ids_are_not_reparsed_as_launch_addresses() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    dead.claim(identity(
        "one",
        "launch:01234567-native",
        SessionRole::Skill,
    ))
    .unwrap()
    .mark_spawning()
    .unwrap();
    let host = computer(home.path());
    let stuck = host.stuck().unwrap();
    assert_eq!(stuck.len(), 1);
    assert_eq!(
        stuck[0].target,
        Target::Session(NativeConversation {
            frontend: AgentKind::Codex,
            native_id: "launch:01234567-native".to_owned(),
        })
    );
    assert_eq!(stuck[0].address, "codex launch:01234567-native");
    assert_eq!(
        host.release(&stuck[0].target, &mut |_| panic!("no process was recorded"))
            .unwrap(),
        Released::NeedsRestart
    );
}

#[test]
fn release_never_stops_an_agent_when_confirmation_was_not_asked() {
    use std::fs::File;
    use std::sync::{Arc, Mutex};

    use fs2::FileExt as _;

    use super::decision::{GroupEvidence, Observed};
    use super::handle::Home;
    use super::process::ProcessProbe;

    struct LockOnFirstGroup {
        lock_path: std::path::PathBuf,
        held: Mutex<Option<File>>,
    }
    impl ProcessProbe for LockOnFirstGroup {
        fn started(&self, _pid: u32) -> Observed {
            Observed::Missing
        }
        fn group(&self, _pid: u32) -> GroupEvidence {
            let mut held = self.held.lock().unwrap();
            if held.is_none() {
                let file = File::open(&self.lock_path).unwrap();
                file.try_lock_exclusive().unwrap();
                *held = Some(file);
            }
            GroupEvidence::Empty
        }
        fn members(&self, _pid: u32) -> Option<Vec<(u32, String)>> {
            None
        }
    }

    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut lease = dead.claim(identity("one", "a", SessionRole::Main)).unwrap();
    run(
        home.path(),
        &mut lease,
        "one",
        &AgentProcess {
            pid: 1_999_999_999,
            started: Some("then".to_owned()),
        },
    );
    let guards = computer(home.path()).guards();
    let probe = Arc::new(LockOnFirstGroup {
        lock_path: guards.lock("one"),
        held: Mutex::new(None),
    });
    let host = Home {
        probe,
        ..computer(home.path())
    };
    let target = Target::parse(AgentKind::Codex, "a");
    let result = host
        .release(&target, &mut |_| panic!("clear path must not ask"))
        .unwrap();
    assert_eq!(result, Released::StillRunning);
    assert!(!guards.stop("one").exists());
}
