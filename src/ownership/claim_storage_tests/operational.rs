//! Every operational boundary refuses ordinary damaged claim storage.

use super::{damage, vectors};
use crate::agent::AgentKind;
use crate::ownership::handle::ClaimRefusal;
use crate::ownership::model::{BindingReceipt, LaunchState, NativeConversation, SessionRole};
use crate::ownership::recovery::Reach;
use crate::ownership::release::Target;
use crate::ownership::schema::{Record, RecordError};
use crate::ownership::service::{Held, Scope};
use crate::ownership::store::Expected;
use crate::ownership::test_support::{BOOT, computer, identity, ownership};

fn damaged<T>(result: Result<T, RecordError>, label: &str) {
    assert!(
        result.is_err_and(|error| matches!(error, RecordError::Damaged(_))),
        "{label}"
    );
}

fn conversation() -> NativeConversation {
    NativeConversation {
        frontend: AgentKind::Codex,
        native_id: "conversation".to_owned(),
    }
}

#[test]
fn snapshots_and_targeted_reads_validate_claims_without_mutation() {
    for (name, sql) in damage() {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let _lease = mine
            .claim(identity("original", "conversation", SessionRole::Main))
            .unwrap();
        let record = Record::open(home.path(), BOOT).unwrap();
        let read_only = Record::open_read_only(home.path(), BOOT).unwrap().unwrap();
        let conn = rusqlite::Connection::open(&record.file.path).unwrap();
        conn.execute_batch(sql).unwrap();
        let before = std::fs::read(&record.file.path).unwrap();
        for opened in [&record, &read_only] {
            damaged(opened.contents(), name);
            damaged(opened.owner_of(&conversation()), name);
            damaged(opened.launch("original"), name);
            damaged(opened.instance_owners("tab"), name);
            assert!(opened.conn.is_autocommit());
        }
        assert_eq!(std::fs::read(&record.file.path).unwrap(), before);
    }
}

#[test]
fn snapshots_refuse_every_unreadable_row() {
    for (name, sql) in vectors().rows {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let _lease = mine
            .claim(identity("original", "conversation", SessionRole::Main))
            .unwrap();
        let record = Record::open(home.path(), BOOT).unwrap();
        let conn = rusqlite::Connection::open(&record.file.path).unwrap();
        conn.execute_batch(sql).unwrap();
        damaged(record.contents(), name);
    }
}

#[test]
fn a_recorded_conversation_needs_its_exact_claim_in_every_launch_state() {
    for state in ["claimed", "spawning", "running", "stopping", "reserved"] {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let _lease = mine
            .claim(identity("original", "conversation", SessionRole::Main))
            .unwrap();
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute("UPDATE launches SET state = ?1", [state])
            .unwrap();
        let record = Record::open(home.path(), BOOT).unwrap();
        assert!(record.contents().is_ok(), "{state}");
        conn.execute_batch(
            "CREATE TEMP TABLE saved AS SELECT * FROM claims; DELETE FROM main.claims",
        )
        .unwrap();
        damaged(record.contents(), state);
        damaged(record.launch("original"), state);
        damaged(mine.maintain(|_| None), state);
        damaged(mine.leave(), state);
        conn.execute_batch("INSERT INTO claims SELECT * FROM saved")
            .unwrap();
        assert_eq!(record.contents().unwrap().owners.len(), 1, "{state}");
    }
}

#[test]
fn extra_claims_and_unknown_conversations_stay_usable() {
    for (name, sql) in vectors().intact {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let _lease = mine
            .claim(identity("original", "conversation", SessionRole::Main))
            .unwrap();
        let record = Record::open(home.path(), BOOT).unwrap();
        let conn = rusqlite::Connection::open(&record.file.path).unwrap();
        conn.execute_batch(sql).unwrap();
        record.contents().expect(name);
        record.launch("original").expect(name);
        record.rename(mine.tui_id(), "tab", "renamed").expect(name);
        mine.claim(identity("next", "next", SessionRole::Additional))
            .expect(name);
    }
}

#[test]
fn maintenance_protection_and_release_refuse_damaged_claims() {
    for (name, sql) in damage() {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let _lease = mine
            .claim(identity("original", "conversation", SessionRole::Main))
            .unwrap();
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch(sql).unwrap();
        let before = std::fs::read(&mine.record_file().path).unwrap();
        damaged(mine.maintain(|_| None), name);
        assert!(mine.protects(Held::Session(&conversation())), "{name}");
        assert!(mine.protects(Held::Instance("tab")), "{name}");
        damaged(mine.judge_refusal("original", &conversation()), name);
        damaged(mine.recover(Reach::StopIdentified, Scope::Machine), name);
        damaged(mine.release_reserved_main(), name);
        damaged(mine.leave(), name);
        damaged(
            computer(home.path()).release(&Target::Session(conversation()), &mut |_| true),
            name,
        );
        damaged(computer(home.path()).clear_all(), name);
        let mut unknown = identity("new", "unused", SessionRole::Skill);
        unknown.native_id = None;
        assert!(
            matches!(
                mine.claim(unknown),
                Err(ClaimRefusal::Record(RecordError::Damaged(_)))
            ),
            "{name}"
        );
        assert!(!computer(home.path()).guards().stop("original").exists());
        assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);
    }
}

#[test]
fn ownership_mutations_validate_claims_before_changing_any_row() {
    for (name, sql) in damage() {
        for operation in [
            "claim", "add", "clear", "release", "prepared", "rotation", "idle", "advance",
            "spawning", "agent", "started", "rename",
        ] {
            let home = tempfile::tempdir().unwrap();
            let mine = ownership(home.path(), "brain", true, std::process::id());
            let mut wanted = identity("original", "conversation", SessionRole::Additional);
            wanted.instance_id = Some("tab".to_owned());
            let mut lease = mine.claim(wanted).unwrap();
            lease.mark_spawning().unwrap();
            let mut record = Record::open(home.path(), BOOT).unwrap();
            let next = NativeConversation {
                frontend: AgentKind::Codex,
                native_id: "next".to_owned(),
            };
            record.add_claim(&next, "original").unwrap();
            let owner = record.launch("original").unwrap().unwrap();
            let receipt = BindingReceipt {
                tui_id: mine.tui_id(),
                launch_nonce: "original".to_owned(),
                conversation: next.clone(),
                revision: owner.launch.revision,
            };
            let conn = rusqlite::Connection::open(&record.file.path).unwrap();
            conn.execute_batch(sql).unwrap();
            let before = std::fs::read(&record.file.path).unwrap();
            let label = format!("{name}: {operation}");
            match operation {
                "claim" => {
                    let mut fresh = owner.launch.clone();
                    fresh.launch_nonce = "new".to_owned();
                    fresh.native_id = None;
                    damaged(record.claim(&fresh, None, Expected::Free), &label);
                }
                "add" => damaged(record.add_claim(&next, "original"), &label),
                "clear" => damaged(record.clear("original", owner.launch.revision), &label),
                "release" => damaged(record.release(mine.tui_id(), "original"), &label),
                "prepared" => damaged(record.clear_prepared(&owner.launch), &label),
                "rotation" => damaged(
                    record.settle_rotation(mine.tui_id(), &owner.launch, &receipt),
                    &label,
                ),
                "idle" => damaged(record.remove_idle_tui(mine.tui_id()), &label),
                "advance" => damaged(
                    record.advance(mine.tui_id(), "original", LaunchState::Stopping),
                    &label,
                ),
                "spawning" => damaged(
                    record.publish_spawning(mine.tui_id(), "original", &mut None),
                    &label,
                ),
                "agent" => damaged(record.record_agent(mine.tui_id(), "original", 99), &label),
                "started" => damaged(
                    record.record_start_time(mine.tui_id(), "original", 99, "then"),
                    &label,
                ),
                "rename" => damaged(record.rename(mine.tui_id(), "tab", "renamed"), &label),
                _ => unreachable!(),
            }
            assert!(record.conn.is_autocommit());
            assert_eq!(std::fs::read(&record.file.path).unwrap(), before, "{label}");
        }
    }
}
