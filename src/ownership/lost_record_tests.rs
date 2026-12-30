//! A record that disappears, or is replaced, while conversations are in use.

use std::path::Path;

use super::handle::{ClaimRefusal, Ownership};
use super::model::{NativeConversation, SessionRole};
use super::recovery::{Reach, Settled};
use super::schema::{Record, RecordError, ownership_dir, record_path};
use super::service::{Held, Scope};
use super::test_support::{BOOT, Guarded, computer, ended, identity, ownership, tui};
use crate::agent::AgentKind;

const NEXT_BOOT: &str = "00000000-0000-0000-0000-00000000b008";

fn refuses(result: &Result<super::lease::LaunchLease, ClaimRefusal>) -> bool {
    matches!(result, Err(ClaimRefusal::Record(RecordError::Lost)))
}

fn is_lost<T>(result: &Result<T, RecordError>) -> bool {
    matches!(result, Err(RecordError::Lost))
}

fn main_of(ownership: &Ownership, nonce: &str) -> Result<super::lease::LaunchLease, ClaimRefusal> {
    ownership.claim(identity(nonce, "shared", SessionRole::Main))
}

/// Everything a process can do to get the conversation `shared` is refused, and
/// no record appears.
fn nobody_can_claim(home: &Path, registered: &[&Ownership]) {
    let before = std::fs::read(record_path(home, BOOT)).ok();
    assert!(is_lost(&Record::open(home, BOOT)));
    assert!(is_lost(&Record::open_read_only(home, BOOT)));
    assert!(is_lost(&Ownership::register(
        computer(home),
        tui("fresh", true, std::process::id())
    )));
    for other in registered {
        assert!(refuses(&main_of(other, "again")));
        assert!(is_lost(&other.record_file().require_current()));
        assert!(is_lost(&other.maintain(|_| None)));
        assert!(is_lost(
            &other.recover(Reach::StopIdentified, Scope::Machine)
        ));
        let shared = NativeConversation {
            frontend: AgentKind::Codex,
            native_id: "shared".to_owned(),
        };
        assert!(other.protects(Held::Session(&shared)));
    }
    assert!(is_lost(&computer(home).clear_all()));
    assert_eq!(std::fs::read(record_path(home, BOOT)).ok(), before);
}

#[test]
fn a_fresh_process_cannot_claim_after_the_record_was_deleted() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let other = ownership(home.path(), "family", true, std::process::id());
    let mut lease = main_of(&live, "one").unwrap();
    lease.mark_spawning().unwrap();
    // Nobody would ever put this one back: its TUI is gone, and nothing tells
    // whether its agent runs.
    let mut uncertain = ended(home.path(), "work")
        .claim(identity("two", "uncertain", SessionRole::Skill))
        .unwrap();
    uncertain.mark_spawning().unwrap();

    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();
    nobody_can_claim(home.path(), &[&live, &other]);
    std::fs::remove_dir_all(ownership_dir(home.path())).unwrap();
    nobody_can_claim(home.path(), &[&live, &other]);
    assert!(!ownership_dir(home.path()).exists());
}

#[test]
fn a_leftover_agent_of_a_lost_record_is_neither_stopped_nor_replaced() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut lease = main_of(&dead, "old").unwrap();
    let agent = Guarded::start(home.path(), &mut lease, "old");
    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();
    nobody_can_claim(home.path(), &[]);
    assert!(agent.is_running());
}

#[test]
fn a_replaced_record_is_as_lost_as_a_deleted_one() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let path = record_path(home.path(), BOOT);
    let copy = path.with_extension("copy");
    // Valid, and older than the claim below.
    std::fs::copy(&path, &copy).unwrap();
    let mut lease = main_of(&live, "one").unwrap();
    lease.mark_spawning().unwrap();

    std::fs::rename(&copy, &path).unwrap();
    nobody_can_claim(home.path(), &[&live]);
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, b"").unwrap();
    nobody_can_claim(home.path(), &[&live]);
}

#[test]
fn the_same_record_counts_again_when_it_comes_back() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let path = record_path(home.path(), BOOT);
    let away = path.with_extension("away");
    std::fs::rename(&path, &away).unwrap();
    nobody_can_claim(home.path(), &[&live]);
    std::fs::rename(&away, &path).unwrap();
    assert!(main_of(&live, "one").is_ok());
}

#[test]
fn a_restart_starts_over() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let mut lease = main_of(&live, "one").unwrap();
    lease.mark_spawning().unwrap();
    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();

    let mut restarted = computer(home.path());
    restarted.boot_id = NEXT_BOOT.to_owned();
    let next = Ownership::register(restarted, tui("brain", true, std::process::id())).unwrap();
    assert!(main_of(&next, "two").is_ok());
    assert!(
        refuses(&main_of(&live, "three")),
        "an old handle stays lost"
    );
}

#[test]
fn a_loss_during_a_transaction_takes_the_answer_back() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let answer = live.with_record(|_| {
        std::fs::remove_file(record_path(home.path(), BOOT))?;
        Ok("granted")
    });
    assert!(is_lost(&answer));
}

#[test]
fn a_stop_that_was_confirmed_after_the_loss_lets_the_tab_go() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let mut lease = main_of(&live, "one").unwrap();
    lease.mark_spawning().unwrap();
    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();
    assert!(is_lost(&lease.confirm_exit()));
    assert!(is_lost(&live.leave()));
    assert_eq!(
        live.recover(Reach::ClearStopped, Scope::Machine).ok(),
        None::<Vec<(_, Settled)>>
    );
}

#[test]
fn a_record_lost_during_release_confirmation_stops_nothing() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut lease = main_of(&dead, "old").unwrap();
    let agent = Guarded::start(home.path(), &mut lease, "old");
    let target = super::release::Target::parse(AgentKind::Codex, "shared");
    let result = computer(home.path()).release(&target, &mut |_| {
        std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();
        true
    });
    assert!(is_lost(&result));
    assert!(agent.is_running());
    assert!(!computer(home.path()).guards().stop("old").exists());
}

#[test]
fn deleting_record_and_witness_never_lets_an_open_handle_recreate_it() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();
    std::fs::remove_dir_all(super::witness::witness_dir(home.path())).unwrap();
    assert!(is_lost(&live.recover(Reach::ClearStopped, Scope::Machine)));
    assert!(!record_path(home.path(), BOOT).exists());
}

#[test]
fn retained_handles_require_the_original_witness_for_every_operation() {
    use super::test_support::{WitnessLoss, original_witness, restore_witness};

    for loss in WitnessLoss::ALL {
        let home = tempfile::tempdir().unwrap();
        let live = ownership(home.path(), "brain", true, std::process::id());
        let mut claimed = main_of(&live, "claimed").unwrap();
        let mut spawning = live
            .claim(identity("spawning", "second", SessionRole::Additional))
            .unwrap();
        spawning.mark_spawning().unwrap();
        let mut record = Record::open(home.path(), BOOT).unwrap();
        let owner = record.launch("claimed").unwrap().unwrap();
        let note = original_witness(home.path());
        let before = std::fs::read(&record.file.path).unwrap();
        loss.apply(home.path());

        assert!(is_lost(&record.file.require_current()), "{loss:?}");
        assert!(is_lost(&record.contents()));
        assert!(is_lost(
            &record.clear(&owner.launch.launch_nonce, owner.launch.revision)
        ));
        assert!(is_lost(&record.release(live.tui_id(), "claimed")));
        nobody_can_claim(home.path(), &[&live]);
        let conversation = NativeConversation {
            frontend: AgentKind::Codex,
            native_id: "unclaimed".to_owned(),
        };
        assert!(matches!(
            live.check_fresh_fallback(&conversation),
            Err(ClaimRefusal::Record(RecordError::Lost))
        ));
        assert!(is_lost(&live.judge_refusal("claimed", &conversation)));
        assert!(live.protects(Held::Session(&conversation)));
        assert!(live.protects(Held::Instance("unclaimed")));
        assert!(is_lost(&claimed.mark_spawning()));
        assert!(is_lost(&spawning.recheck_before_spawn()));
        assert!(is_lost(&spawning.mark_running(std::process::id())));
        assert!(is_lost(&spawning.mark_stopping()));
        assert!(is_lost(&claimed.confirm_exit()));
        assert!(is_lost(&spawning.release()));
        assert!(is_lost(&live.release_reserved_main()));
        assert!(is_lost(&live.leave()));
        assert_eq!(std::fs::read(&record.file.path).unwrap(), before);

        restore_witness(home.path(), &note);
        record.file.require_current().unwrap();
        assert_eq!(record.launch("claimed").unwrap(), Some(owner));
        spawning.recheck_before_spawn().unwrap();
        claimed.mark_spawning().unwrap();
        live.claim(identity("restored", "unclaimed", SessionRole::Skill))
            .unwrap();
    }
}

#[test]
fn retained_handles_refuse_a_valid_note_larger_than_eight_kib() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "brain", true, std::process::id());
    let mut lease = main_of(&live, "claimed").unwrap();
    let record = Record::open(home.path(), BOOT).unwrap();
    let path = super::witness::witness_path(home.path(), BOOT);
    let mut note = std::fs::read(&path).unwrap();
    note.resize(8192, b' ');
    std::fs::write(&path, &note).unwrap();
    record.file.require_current().unwrap();
    record.contents().unwrap();
    let before = std::fs::read(&record.file.path).unwrap();

    note.push(b' ');
    std::fs::write(&path, &note).unwrap();
    assert!(is_lost(&record.file.require_current()));
    assert!(is_lost(&record.contents()));
    assert!(is_lost(&live.record_file().require_current()));
    assert!(is_lost(&lease.mark_spawning()));
    assert_eq!(std::fs::read(&record.file.path).unwrap(), before);

    note.truncate(8192);
    std::fs::write(&path, &note).unwrap();
    record.file.require_current().unwrap();
    lease.mark_spawning().unwrap();
}
