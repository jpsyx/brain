//! The file and the note stay the same, but the database inside no longer names
//! itself. A handle opened before that is as lost as one opened after it.

use std::cell::RefCell;

use super::handle::ClaimRefusal;
use super::lease::LaunchLease;
use super::model::{BindingReceipt, LaunchState, NativeConversation, SessionRole};
use super::recovery::Reach;
use super::release::Target;
use super::schema::{Record, RecordError, record_path};
use super::service::{Held, Scope};
use super::spawning_tests::OperationBoundary;
use super::store::{ClaimOutcome, Expected};
use super::test_support::{
    BOOT, Guarded, IdentityLoss, WitnessLoss, computer, edit_record, ended, identity,
    original_witness, ownership, restore_identity, restore_witness, tui,
};
use super::updates::Change;
use crate::agent::AgentKind;

/// The operations that did anything but report the loss.
#[derive(Default)]
struct Accepted(Vec<&'static str>);

impl Accepted {
    fn check<T>(&mut self, operation: &'static str, result: &Result<T, RecordError>) {
        if !matches!(result, Err(RecordError::Lost)) {
            self.0.push(operation);
        }
    }

    fn check_claim(&mut self, operation: &'static str, result: &Result<LaunchLease, ClaimRefusal>) {
        if !matches!(result, Err(ClaimRefusal::Record(RecordError::Lost))) {
            self.0.push(operation);
        }
    }
}

fn conversation(id: &str) -> NativeConversation {
    NativeConversation {
        frontend: AgentKind::Codex,
        native_id: id.to_owned(),
    }
}

fn content(home: &tempfile::TempDir) -> Vec<u8> {
    std::fs::read(record_path(home.path(), BOOT)).unwrap()
}

#[test]
fn a_retained_connection_refuses_every_read_after_the_identity_is_lost() {
    for loss in IdentityLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let _lease = mine
            .claim(identity("original", "conversation", SessionRole::Main))
            .unwrap();
        let writable = Record::open(home.path(), BOOT).unwrap();
        let read_only = Record::open_read_only(home.path(), BOOT).unwrap().unwrap();
        let row = writable.launch("original").unwrap().unwrap().launch;
        loss.apply(home.path());
        let before = content(&home);

        for record in [&writable, &read_only] {
            let mut accepted = Accepted::default();
            accepted.check("contents", &record.contents());
            accepted.check("owner", &record.owner_of(&conversation("conversation")));
            accepted.check("launch", &record.launch("original"));
            accepted.check("instance", &record.instance_owners("tab"));
            accepted.check("spawn barrier", &record.recheck_spawning(&row, &row));
            assert!(accepted.0.is_empty(), "{loss:?}: {:?}", accepted.0);
            assert!(record.conn.is_autocommit());
        }
        assert_eq!(content(&home), before);
    }
}

#[test]
fn a_retained_connection_refuses_every_write_after_the_identity_is_lost() {
    for loss in IdentityLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let mut lease = mine
            .claim(identity("original", "conversation", SessionRole::Main))
            .unwrap();
        lease.mark_spawning().unwrap();
        let mut record = Record::open(home.path(), BOOT).unwrap();
        let next = conversation("next");
        record.add_claim(&next, "original").unwrap();
        let owner = record.launch("original").unwrap().unwrap();
        let row = &owner.launch;
        let receipt = BindingReceipt {
            tui_id: mine.tui_id(),
            launch_nonce: "original".to_owned(),
            conversation: next.clone(),
            revision: row.revision,
        };
        let mut fresh = row.clone();
        fresh.launch_nonce = "fresh".to_owned();
        fresh.native_id = None;
        let title = Change::Title("renamed".to_owned());
        let id = mine.tui_id();
        loss.apply(home.path());
        let before = content(&home);

        let mut accepted = Accepted::default();
        accepted.check(
            "register",
            &record.insert_tui(&tui("other", true, std::process::id())),
        );
        accepted.check("claim", &record.claim(&fresh, None, Expected::Free));
        accepted.check("add", &record.add_claim(&next, "original"));
        accepted.check("title", &record.apply_current(row, &title, || true));
        accepted.check("rename", &record.rename(id, "tab", "renamed"));
        accepted.check(
            "rotation",
            &record.settle_rotation(id, &owner.launch, &receipt),
        );
        accepted.check("agent", &record.record_agent(id, "original", 99));
        accepted.check(
            "started",
            &record.record_start_time(id, "original", 99, "then"),
        );
        accepted.check(
            "advance",
            &record.advance(id, "original", LaunchState::Stopping),
        );
        let mut published = None;
        accepted.check(
            "spawning",
            &record.publish_spawning(id, "original", &mut published),
        );
        accepted.check("prepared", &record.clear_prepared(row));
        accepted.check("clear", &record.clear("original", row.revision));
        accepted.check("release", &record.release(id, "original"));
        accepted.check("idle", &record.remove_idle_tui(id));
        assert!(accepted.0.is_empty(), "{loss:?}: {:?}", accepted.0);
        assert!(published.is_none());
        assert!(record.conn.is_autocommit());
        assert_eq!(content(&home), before, "{loss:?}");

        restore_identity(home.path());
        assert_eq!(record.launch("original").unwrap(), Some(owner));
        assert_eq!(
            record.claim(&fresh, None, Expected::Free).unwrap(),
            ClaimOutcome::Granted
        );
    }
}

#[test]
fn an_open_tui_refuses_claims_spawns_and_settlement_until_the_identity_is_restored() {
    for loss in IdentityLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let mut claimed = mine
            .claim(identity("claimed", "first", SessionRole::Main))
            .unwrap();
        let mut spawning = mine
            .claim(identity("spawning", "second", SessionRole::Additional))
            .unwrap();
        spawning.mark_spawning().unwrap();
        loss.apply(home.path());
        let before = content(&home);

        let free = conversation("free");
        let mut unknown = identity("unknown", "unused", SessionRole::Skill);
        unknown.native_id = None;
        let mut accepted = Accepted::default();
        accepted.check_claim(
            "claim",
            &mine.claim(identity("known", "free", SessionRole::Skill)),
        );
        accepted.check_claim("claim without an ID", &mine.claim(unknown));
        if !matches!(
            mine.check_fresh_fallback(&free),
            Err(ClaimRefusal::Record(RecordError::Lost))
        ) {
            accepted.0.push("fallback");
        }
        accepted.check("refusal", &mine.judge_refusal("claimed", &free));
        accepted.check("publish", &claimed.mark_spawning());
        accepted.check("spawn barrier", &spawning.recheck_before_spawn());
        accepted.check("running", &spawning.mark_running(std::process::id()));
        accepted.check("stopping", &spawning.mark_stopping());
        accepted.check("stopping at once", &spawning.try_mark_stopping());
        accepted.check("rename", &mine.rename("tab", "renamed"));
        accepted.check("maintain", &mine.maintain(|_| None));
        accepted.check(
            "recover",
            &mine.recover(Reach::StopIdentified, Scope::Machine),
        );
        accepted.check("reservation", &mine.release_reserved_main());
        accepted.check("leave", &mine.leave());
        assert!(accepted.0.is_empty(), "{loss:?}: {:?}", accepted.0);
        assert!(mine.protects(Held::Session(&free)), "{loss:?}");
        assert!(mine.protects(Held::Instance("free")), "{loss:?}");
        assert_eq!(content(&home), before, "{loss:?}");

        restore_identity(home.path());
        assert!(!mine.protects(Held::Session(&free)));
        spawning.recheck_before_spawn().unwrap();
        // A launch whose publication failed is dropped, never tried again.
        drop(claimed);
        let mut restored = mine
            .claim(identity("restored", "first", SessionRole::Main))
            .unwrap();
        restored.mark_spawning().unwrap();
        restored.recheck_before_spawn().unwrap();
        mine.maintain(|_| None).unwrap();
    }
}

#[test]
fn a_confirmed_exit_is_not_recorded_while_the_identity_is_lost() {
    for loss in IdentityLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let mut main = mine
            .claim(identity("main", "first", SessionRole::Main))
            .unwrap();
        let mut other = mine
            .claim(identity("other", "second", SessionRole::Additional))
            .unwrap();
        main.mark_spawning().unwrap();
        other.mark_spawning().unwrap();
        loss.apply(home.path());
        let before = content(&home);

        let mut accepted = Accepted::default();
        accepted.check("exit", &main.confirm_exit());
        accepted.check("release", &other.release());
        assert!(accepted.0.is_empty(), "{loss:?}: {:?}", accepted.0);
        assert_eq!(content(&home), before, "{loss:?}");
    }
}

#[test]
fn an_identity_lost_after_publication_refuses_the_spawn_and_keeps_its_cleanup() {
    for loss in IdentityLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let mut lease = mine
            .claim(identity("first", "conversation", SessionRole::Main))
            .unwrap();
        let path = home.path().to_owned();
        let boundary = OperationBoundary::install(move || loss.apply(&path));
        lease.mark_spawning().unwrap();
        drop(boundary);

        assert!(
            matches!(lease.recheck_before_spawn(), Err(RecordError::Lost)),
            "{loss:?}"
        );
        lease.cancel_before_spawn();
        drop(lease);
        assert!(matches!(mine.maintain(|_| None), Err(RecordError::Lost)));

        restore_identity(home.path());
        let record = Record::open(home.path(), BOOT).unwrap();
        assert!(record.launch("first").unwrap().is_some());
        mine.maintain(|_| None).unwrap();
        assert!(record.launch("first").unwrap().is_none());
    }
}

thread_local! {
    static WRITER: RefCell<Option<rusqlite::Connection>> = const { RefCell::new(None) };
}

fn commit_other_writer(_attempts: i32) -> bool {
    WRITER.with(|writer| {
        writer
            .borrow_mut()
            .take()
            .is_some_and(|writer| writer.execute_batch("COMMIT").is_ok())
    })
}

#[test]
fn a_claim_that_waited_for_another_writer_checks_the_identity_it_left() {
    for loss in IdentityLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let lease = mine
            .claim(identity("first", "conversation", SessionRole::Main))
            .unwrap();
        let mut record = Record::open(home.path(), BOOT).unwrap();
        let mut fresh = record.launch("first").unwrap().unwrap().launch;
        fresh.launch_nonce = "fresh".to_owned();
        fresh.native_id = None;
        let writer = rusqlite::Connection::open(record_path(home.path(), BOOT)).unwrap();
        writer
            .execute_batch(&format!("BEGIN IMMEDIATE; {}", loss.sql()))
            .unwrap();
        WRITER.with(|slot| slot.borrow_mut().replace(writer));
        record.conn.busy_handler(Some(commit_other_writer)).unwrap();

        let result = record.claim(&fresh, None, Expected::Free);

        assert!(WRITER.with(|slot| slot.borrow().is_none()), "never waited");
        assert!(
            matches!(result, Err(RecordError::Lost)),
            "{loss:?}: {result:?}"
        );
        drop(lease);
    }
}

#[test]
fn a_leftover_agent_is_not_stopped_when_the_identity_is_lost_during_confirmation() {
    for loss in IdentityLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let dead = ended(home.path(), "brain");
        let mut lease = dead
            .claim(identity("old", "shared", SessionRole::Main))
            .unwrap();
        let agent = Guarded::start(home.path(), &mut lease, "old");
        let result =
            computer(home.path()).release(&Target::Session(conversation("shared")), &mut |_| {
                loss.apply(home.path());
                true
            });
        assert!(
            matches!(result, Err(RecordError::Lost)),
            "{loss:?}: {result:?}"
        );
        assert!(agent.is_running());
        assert!(!computer(home.path()).guards().stop("old").exists());
    }
}

#[test]
fn the_same_identity_written_again_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut lease = mine
        .claim(identity("first", "conversation", SessionRole::Main))
        .unwrap();
    let read_only = Record::open_read_only(home.path(), BOOT).unwrap().unwrap();
    edit_record(home.path(), "UPDATE meta SET record_id = record_id");
    restore_identity(home.path());

    assert_eq!(read_only.contents().unwrap().owners.len(), 1);
    lease.mark_spawning().unwrap();
    lease.recheck_before_spawn().unwrap();
    mine.claim(identity("second", "next", SessionRole::Additional))
        .unwrap();
    mine.maintain(|_| None).unwrap();
    lease.confirm_exit().unwrap();
}

#[test]
fn neither_the_note_nor_the_identity_inside_stands_in_for_the_other() {
    for witness in WitnessLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let _lease = mine
            .claim(identity("first", "conversation", SessionRole::Main))
            .unwrap();
        let record = Record::open(home.path(), BOOT).unwrap();
        let note = original_witness(home.path());
        let lost = || matches!(record.contents(), Err(RecordError::Lost));

        IdentityLoss::Changed.apply(home.path());
        // Files only, so that a UI can ask without waiting for the database.
        record.file.require_current().unwrap();
        assert!(lost(), "{witness:?}");
        witness.apply(home.path());
        assert!(lost(), "{witness:?}");
        restore_witness(home.path(), &note);
        assert!(lost(), "{witness:?}");
        restore_identity(home.path());
        assert!(!lost(), "{witness:?}");
        witness.apply(home.path());
        assert!(lost(), "{witness:?}");
        restore_witness(home.path(), &note);
        assert!(!lost(), "{witness:?}");
    }
}
