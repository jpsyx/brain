//! Evidence can change while migration checks its recovery destinations.

use std::fs::File;
use std::sync::{Arc, Once};

use fs2::FileExt as _;

use super::*;
use crate::ownership::decision::{GroupEvidence, Observed};
use crate::ownership::model::{AgentProcess, LaunchState, SessionRole};
use crate::ownership::process::ProcessProbe;
use crate::ownership::test_support::{BOOT, computer, ended, identity, run};

struct DuringProbe {
    first: Once,
    change: Box<dyn Fn() + Send + Sync>,
    guard: File,
}

impl ProcessProbe for DuringProbe {
    fn started(&self, _: u32) -> Observed {
        self.first.call_once(&self.change);
        Observed::Missing
    }

    fn group(&self, _: u32) -> GroupEvidence {
        // A guard that arrives after recovery saw an unlocked file.
        self.guard.try_lock_exclusive().unwrap();
        GroupEvidence::Unreadable
    }

    fn members(&self, _: u32) -> Option<Vec<(u32, String)>> {
        None
    }
}

fn verify_no_request(held: bool, change: impl Fn(&Path) + Send + Sync + 'static) {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let tui = ended(home, "family");
    let mut lease = tui.claim(identity("old", "a", SessionRole::Main)).unwrap();
    run(
        home,
        &mut lease,
        "old",
        &AgentProcess {
            pid: 2001,
            started: None,
        },
    );
    let mut host = computer(home);
    let guard = File::open(host.guards().lock("old")).unwrap();
    if held {
        guard.try_lock_exclusive().unwrap();
    }
    let path = home.to_path_buf();
    host.probe = Arc::new(DuringProbe {
        first: Once::new(),
        change: Box::new(move || change(&path)),
        guard,
    });

    assert!(settle_leftovers(&host).is_err());
    assert!(
        !host.guards().stop("old").exists(),
        "unverified stop request"
    );
    assert!(host.guards().lock("old").exists());
}

#[test]
fn an_agent_identified_only_after_preflight_receives_no_request() {
    verify_no_request(false, |_| {});
}

#[test]
fn a_launch_changed_during_preflight_receives_no_request() {
    verify_no_request(true, |home| {
        let record = Record::open(home, BOOT).unwrap();
        let owner = record.launch("old").unwrap().unwrap();
        assert!(
            record
                .advance(owner.tui.tui_id, "old", LaunchState::Stopping)
                .unwrap()
        );
    });
}

#[test]
fn a_record_replaced_during_preflight_cannot_authorize_recovery() {
    verify_no_request(true, |home| {
        let db = schema::record_path(home, BOOT);
        let copy = db.with_extension("replacement");
        std::fs::copy(&db, &copy).unwrap();
        std::fs::rename(copy, db).unwrap();
    });
}
