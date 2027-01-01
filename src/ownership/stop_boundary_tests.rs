//! SQLite/guard-file races at the stop boundary, with no live agent or signals.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use fs2::FileExt as _;

use super::decision::{GroupEvidence, Observed};
use super::handle::{ClaimRefusal, Home, Ownership};
use super::model::{AgentProcess, LaunchState, NativeConversation, SessionRole};
use super::process::ProcessProbe;
use super::recovery::{Reach, Settled};
use super::release::{Released, Target};
use super::schema::{Record, RecordError, record_path};
use super::service::Scope;
use super::test_support::{
    BOOT, IdentityLoss, WitnessLoss, computer, identity, ownership, run, tui,
};
use crate::agent::AgentKind;

const TUI_PID: u32 = 1_999_999_998;
const AGENT_PID: u32 = 1_999_999_999;

#[derive(Clone, Copy)]
enum Change {
    Remove,
    Replace,
    Advance,
    Witness(WitnessLoss),
    Identity(IdentityLoss),
    Damage(&'static str),
}

struct ChangeOnProbe {
    home: PathBuf,
    change: Change,
    after: usize,
    calls: AtomicUsize,
    damaged: Arc<Mutex<Option<Vec<u8>>>>,
}

impl ProcessProbe for ChangeOnProbe {
    fn started(&self, pid: u32) -> Observed {
        assert_eq!(pid, TUI_PID);
        if self.calls.fetch_add(1, Ordering::SeqCst) + 1 == self.after {
            let path = record_path(&self.home, BOOT);
            match self.change {
                Change::Damage(sql) => {
                    let conn = rusqlite::Connection::open(&path).unwrap();
                    conn.busy_timeout(std::time::Duration::ZERO).unwrap();
                    conn.execute_batch(sql).unwrap();
                    *self.damaged.lock().unwrap() = Some(std::fs::read(path).unwrap());
                }
                Change::Witness(loss) => loss.apply(&self.home),
                Change::Identity(loss) => {
                    loss.apply(&self.home);
                    *self.damaged.lock().unwrap() = Some(std::fs::read(path).unwrap());
                }
                Change::Remove => std::fs::remove_file(path).unwrap(),
                Change::Replace => {
                    let copy = path.with_extension("replacement");
                    std::fs::copy(&path, &copy).unwrap();
                    std::fs::rename(copy, path).unwrap();
                }
                Change::Advance => {
                    let record = Record::open(&self.home, BOOT).unwrap();
                    let owner = record.launch("old").unwrap().unwrap();
                    record
                        .advance(owner.tui.tui_id, "old", LaunchState::Stopping)
                        .unwrap();
                }
            }
        }
        Observed::Missing
    }

    fn group(&self, pid: u32) -> GroupEvidence {
        assert_eq!(pid, AGENT_PID);
        GroupEvidence::Empty
    }

    fn members(&self, _pid: u32) -> Option<Vec<(u32, String)>> {
        None
    }
}

#[derive(Clone, Copy)]
enum Caller {
    Release,
    Refusal,
    Recovery,
    Bulk,
    Claim,
}

fn exercise(caller: Caller, change: Change) {
    let home = tempfile::tempdir().unwrap();
    let dead = ownership(home.path(), "ended", false, TUI_PID);
    let mut lease = dead.claim(identity("old", "a", SessionRole::Main)).unwrap();
    run(
        home.path(),
        &mut lease,
        "old",
        &AgentProcess {
            pid: AGENT_PID,
            started: Some("then".to_owned()),
        },
    );
    let guard = std::fs::File::open(computer(home.path()).guards().lock("old")).unwrap();
    guard.try_lock_exclusive().unwrap();
    let damaged = Arc::new(Mutex::new(None));
    let host = Home {
        probe: Arc::new(ChangeOnProbe {
            home: home.path().to_path_buf(),
            change,
            after: match caller {
                Caller::Recovery | Caller::Bulk => 1,
                _ => 2,
            },
            calls: AtomicUsize::new(0),
            damaged: Arc::clone(&damaged),
        }),
        ..computer(home.path())
    };
    let next = Ownership::register(host.clone(), tui("next", true, std::process::id())).unwrap();
    let conversation = NativeConversation {
        frontend: AgentKind::Codex,
        native_id: "a".to_owned(),
    };
    let result = match caller {
        Caller::Release => host
            .release(&Target::Session(conversation), &mut |_| true)
            .map(|outcome| {
                if matches!(change, Change::Advance) {
                    assert_eq!(outcome, Released::StillRunning);
                }
            }),
        Caller::Refusal => next.judge_refusal("next", &conversation).map(|_| ()),
        Caller::Recovery => next
            .recover(Reach::StopIdentified, Scope::Machine)
            .map(|outcome| {
                if matches!(change, Change::Advance) {
                    assert_eq!(outcome[0].1, Settled::Changed);
                }
            }),
        Caller::Bulk => host.clear_all().map(|_| ()),
        Caller::Claim => next
            .claim(identity("new", "a", SessionRole::Main))
            .map(|_| ())
            .map_err(|error| match error {
                ClaimRefusal::Record(error) => error,
                _ => RecordError::Unavailable("claim did not report record loss".to_owned()),
            }),
    };

    assert!(
        !host.guards().stop("old").exists(),
        "stale evidence sent a guard stop request"
    );
    if let Some(before) = damaged.lock().unwrap().as_ref() {
        assert_eq!(
            std::fs::read(record_path(home.path(), BOOT)).unwrap(),
            *before
        );
    }
    if matches!(change, Change::Advance) {
        result.unwrap();
        assert!(
            Record::open(home.path(), BOOT)
                .unwrap()
                .launch("old")
                .unwrap()
                .is_some()
        );
    } else if matches!(change, Change::Damage(_)) {
        assert!(matches!(result, Err(RecordError::Damaged(_))), "{result:?}");
    } else {
        assert!(matches!(result, Err(RecordError::Lost)), "{result:?}");
    }
    drop(guard);
}

#[test]
fn release_reports_lost_without_stopping_when_the_final_probe_loses_the_record() {
    for change in [Change::Remove, Change::Replace] {
        exercise(Caller::Release, change);
    }
}

#[test]
fn refusal_reports_lost_without_stopping_when_the_final_probe_loses_the_record() {
    for change in [Change::Remove, Change::Replace] {
        exercise(Caller::Refusal, change);
    }
}

#[test]
fn recovery_reports_lost_without_stopping_when_the_final_probe_loses_the_record() {
    for change in [Change::Remove, Change::Replace] {
        exercise(Caller::Recovery, change);
    }
}

#[test]
fn bulk_release_reports_lost_without_stopping_when_the_final_probe_loses_the_record() {
    for change in [Change::Remove, Change::Replace] {
        exercise(Caller::Bulk, change);
    }
}

#[test]
fn claim_reports_lost_without_stopping_when_the_final_probe_loses_the_record() {
    for change in [Change::Remove, Change::Replace] {
        exercise(Caller::Claim, change);
    }
}

#[test]
fn release_reports_still_running_and_keeps_the_launch_when_it_advances_during_the_final_probe() {
    exercise(Caller::Release, Change::Advance);
}

#[test]
fn recovery_reports_changed_and_keeps_the_launch_when_it_advances_during_the_final_probe() {
    exercise(Caller::Recovery, Change::Advance);
}

#[test]
fn guard_stops_recheck_the_witness_after_the_final_probe() {
    for caller in [
        Caller::Release,
        Caller::Refusal,
        Caller::Recovery,
        Caller::Bulk,
        Caller::Claim,
    ] {
        for loss in WitnessLoss::ALL {
            exercise(caller, Change::Witness(loss));
        }
    }
}

#[test]
fn guard_stops_recheck_the_identity_in_the_record_after_the_final_probe() {
    for caller in [
        Caller::Release,
        Caller::Refusal,
        Caller::Recovery,
        Caller::Bulk,
        Caller::Claim,
    ] {
        for loss in IdentityLoss::ALL {
            exercise(caller, Change::Identity(loss));
        }
    }
}

#[test]
fn damaged_claim_storage_after_snapshot_authorizes_no_guard_stop() {
    for caller in [
        Caller::Release,
        Caller::Refusal,
        Caller::Recovery,
        Caller::Bulk,
        Caller::Claim,
    ] {
        for (_, sql) in super::claim_storage_tests::damage() {
            exercise(caller, Change::Damage(sql));
        }
    }
}
