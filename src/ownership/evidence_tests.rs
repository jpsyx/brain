//! What Brain does when the system's facts are not proof. Every fact here is
//! chosen by the test, so nothing depends on timing or on real ID reuse.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::decision::{GroupEvidence, Observed, Unproven};
use super::handle::{ClaimRefusal, Home};
use super::model::{AgentProcess, SessionRole};
use super::process::ProcessProbe;
use super::release::{Released, Target};
use super::schema::Record;
use super::test_support::{BOOT, Guarded, computer, identity, ownership, run, tui};
use crate::agent::AgentKind;

/// An ID far above any the system gives out: the fake below describes it.
const PID: u32 = 1_999_999_999;
const SAME_SECOND: &str = "Sat Dec 26 10:00:00 2026";

/// Answers from a list, and repeats the last answer.
struct Facts {
    groups: Mutex<Vec<GroupEvidence>>,
    asked: AtomicUsize,
}

impl Facts {
    fn new(groups: &[GroupEvidence]) -> Arc<Self> {
        Arc::new(Self {
            groups: Mutex::new(groups.to_vec()),
            asked: AtomicUsize::new(0),
        })
    }
}

impl ProcessProbe for Facts {
    fn started(&self, _pid: u32) -> Observed {
        Observed::Missing
    }

    fn group(&self, _pid: u32) -> GroupEvidence {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let mut groups = self.groups.lock().unwrap();
        if groups.len() > 1 {
            groups.remove(0)
        } else {
            groups[0].clone()
        }
    }

    fn members(&self, _pid: u32) -> Option<Vec<(u32, String)>> {
        Some(vec![(PID, "stranger".to_owned())])
    }
}

fn present(started: &str) -> GroupEvidence {
    GroupEvidence::Present {
        leader: Observed::Started(started.to_owned()),
    }
}

/// A launch `old` of an ended TUI, recorded with `started`, and what the system
/// says about its process ID from now on.
fn left_behind(home: &tempfile::TempDir, started: Option<&str>, facts: &Arc<Facts>) -> Home {
    let dead = ownership(home.path(), "brain", false, PID);
    let mut lease = dead.claim(identity("old", "a", SessionRole::Main)).unwrap();
    let agent = AgentProcess {
        pid: PID,
        started: started.map(str::to_owned),
    };
    run(home.path(), &mut lease, "old", &agent);
    let probe: Arc<dyn ProcessProbe> = Arc::<Facts>::clone(facts);
    Home {
        probe,
        ..computer(home.path())
    }
}

fn release(computer: &Home) -> Released {
    let target = Target::parse(AgentKind::Codex, "a");
    computer
        .release(&target, &mut |_| panic!("nothing here is identified"))
        .unwrap()
}

fn is_recorded(home: &tempfile::TempDir) -> bool {
    let record = Record::open(home.path(), BOOT).unwrap();
    record.launch("old").unwrap().is_some()
}

fn assert_release_skips_agent_probe(lock_held: fn(&std::path::Path, &str) -> Option<bool>) {
    let home = tempfile::tempdir().unwrap();
    let facts = Facts::new(&[GroupEvidence::Empty]);
    let mut computer = left_behind(&home, Some(SAME_SECOND), &facts);
    computer.lock_held = lock_held;

    assert_eq!(
        release(&computer),
        Released::InUse {
            workspace: "brain".to_owned(),
            title: "old tab".to_owned(),
        }
    );
    assert_eq!(facts.asked.load(Ordering::SeqCst), 0);
    assert!(is_recorded(&home));
    assert!(!computer.guards().stop("old").exists());
}

#[test]
fn release_does_not_probe_an_agent_whose_tui_is_live() {
    assert_release_skips_agent_probe(|_, _| Some(true));
}

#[test]
fn release_does_not_probe_an_agent_whose_tui_is_unproven() {
    assert_release_skips_agent_probe(|_, _| None);
}

#[test]
fn a_process_from_the_same_second_is_neither_stopped_nor_taken_for_a_stopped_agent() {
    for started in [Some(SAME_SECOND), None] {
        let home = tempfile::tempdir().unwrap();
        let facts = Facts::new(&[present(SAME_SECOND)]);
        let computer = left_behind(&home, started, &facts);

        let refused = release(&computer);

        assert_eq!(
            refused,
            Released::Unidentified(vec![(PID, "stranger".to_owned())])
        );
        assert!(refused.message().contains("stranger (1999999999)"));
        assert_eq!(computer.clear_all().unwrap().len(), 1);
        let next = super::handle::Ownership::register(
            computer.clone(),
            tui("brain", true, std::process::id()),
        )
        .unwrap();
        assert!(matches!(
            next.claim(identity("new", "a", SessionRole::Main)),
            Err(ClaimRefusal::Protected {
                why: Unproven::Unidentified,
                ..
            })
        ));
        assert!(is_recorded(&home));
        assert!(!computer.guards().stop("old").exists(), "nobody was asked");
    }
}

#[test]
fn an_id_that_provably_went_to_another_process_frees_the_conversation() {
    let home = tempfile::tempdir().unwrap();
    let facts = Facts::new(&[present("Sat Dec 26 10:00:01 2026")]);
    let computer = left_behind(&home, Some(SAME_SECOND), &facts);
    assert_eq!(release(&computer), Released::Cleared);
    assert!(!computer.guards().stop("old").exists(), "nobody was asked");
}

#[test]
fn missing_evidence_protects() {
    let gone = GroupEvidence::Present {
        leader: Observed::Missing,
    };
    let unreadable = GroupEvidence::Present {
        leader: Observed::Unreadable,
    };
    for (group, expected) in [
        (GroupEvidence::Unreadable, Released::Unreadable),
        (unreadable, Released::Unreadable),
        (
            gone,
            Released::ChildrenRemain(vec![(PID, "stranger".to_owned())]),
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let facts = Facts::new(&[group]);
        let computer = left_behind(&home, Some(SAME_SECOND), &facts);
        assert_eq!(release(&computer), expected);
        assert!(is_recorded(&home));
    }
}

#[test]
fn evidence_is_read_again_before_a_conversation_is_cleared() {
    let home = tempfile::tempdir().unwrap();
    // The first look says "stopped". By the next one the ID is in use again,
    // in the same second.
    let facts = Facts::new(&[GroupEvidence::Empty, present(SAME_SECOND)]);
    let computer = left_behind(&home, Some(SAME_SECOND), &facts);
    assert!(matches!(release(&computer), Released::Unidentified(_)));
    assert!(facts.asked.load(Ordering::SeqCst) >= 2);
    assert!(is_recorded(&home));
}

#[test]
fn a_guard_that_ends_during_the_stop_proves_nothing_by_itself() {
    let home = tempfile::tempdir().unwrap();
    let dead = ownership(home.path(), "brain", false, PID);
    let mut lease = dead.claim(identity("old", "a", SessionRole::Main)).unwrap();
    let agent = Guarded::start(home.path(), &mut lease, "old");
    // Its guard ends, and the ID is taken over in the same second.
    let facts = Facts::new(&[present(&super::test_support::started(agent.pid).unwrap())]);
    let probe: Arc<dyn ProcessProbe> = Arc::<Facts>::clone(&facts);
    let computer = Home {
        probe,
        ..computer(home.path())
    };
    let target = Target::parse(AgentKind::Codex, "a");
    let refused = computer.release(&target, &mut |_| true).unwrap();
    assert!(matches!(refused, Released::Unidentified(_)), "{refused:?}");
    assert!(is_recorded(&home));
}

#[test]
fn changed_group_evidence_discards_the_process_list() {
    for (recorded, before) in [
        (
            Some(SAME_SECOND),
            GroupEvidence::Present {
                leader: Observed::Missing,
            },
        ),
        (Some(SAME_SECOND), present(SAME_SECOND)),
        (None, present(SAME_SECOND)),
    ] {
        let home = tempfile::tempdir().unwrap();
        let facts = Facts::new(&[
            before.clone(),
            before,
            present("Sat Dec 26 10:00:01 2026"),
            GroupEvidence::Empty,
        ]);
        let computer = left_behind(&home, recorded, &facts);

        let result = release(&computer);

        assert_eq!(result, Released::Unreadable);
        assert!(!result.message().contains("stranger"));
        assert!(is_recorded(&home));
        assert!(!computer.guards().stop("old").exists());
        assert_eq!(
            release(&computer),
            Released::Cleared,
            "fresh stopped proof permits retry"
        );
    }
}

#[test]
fn unproven_process_messages_never_advise_termination() {
    for result in [
        Released::ChildrenRemain(vec![(PID, "stranger".to_owned())]),
        Released::Unidentified(vec![(PID, "stranger".to_owned())]),
    ] {
        let message = result.message().to_lowercase();
        assert!(!message.contains("end them"), "{message}");
        assert!(!message.contains("end it"), "{message}");
        assert!(!message.contains("kill"), "{message}");
        assert!(
            message.contains("again"),
            "a fresh proof should permit retry: {message}"
        );
    }
}
