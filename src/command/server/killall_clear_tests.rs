use std::path::Path;

use super::*;
use crate::ownership::model::{AgentProcess, SessionRole};
use crate::ownership::schema::{Record, RecordError, ownership_dir, record_path};
use crate::ownership::test_support as owned;

fn cleared(computer: &Home) -> Result<String> {
    let mut out = Vec::new();
    clear_conversations(computer, &mut out, Theme::dark(false))?;
    Ok(String::from_utf8(out)?)
}

/// An ended TUI that never recorded which process it started.
fn unrecorded(home: &Path, id: &str) {
    owned::ended(home, "family")
        .claim(owned::identity(id, id, SessionRole::Main))
        .unwrap()
        .mark_spawning()
        .unwrap();
}

#[test]
fn with_nothing_stuck_it_says_nothing_and_drops_what_is_proven_stopped() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(cleared(&owned::computer(home.path())).unwrap(), "");
    assert!(!ownership_dir(home.path()).exists());

    let lease = owned::ended(home.path(), "family")
        .claim(owned::identity("one", "a", SessionRole::Main))
        .unwrap();
    // As a crash leaves it: nothing gives the claim back.
    std::mem::forget(lease);
    assert_eq!(cleared(&owned::computer(home.path())).unwrap(), "");
    let record = Record::open(home.path(), owned::BOOT).unwrap();
    assert!(record.contents().unwrap().owners.is_empty());
}

#[test]
fn it_stops_a_leftover_agent_and_says_that_its_conversation_is_free() {
    let home = tempfile::tempdir().unwrap();
    let mut lease = owned::ended(home.path(), "family")
        .claim(owned::identity("one", "a", SessionRole::Main))
        .unwrap();
    let agent = owned::Guarded::start(home.path(), &mut lease, "one");
    assert_eq!(
        cleared(&owned::computer(home.path())).unwrap(),
        "Stopping the agents they left...\nTheir conversations can be opened again.\n"
    );
    assert!(!agent.is_running());
}

#[test]
fn it_names_what_is_left_and_suggests_a_command_only_where_one_can_help() {
    let home = tempfile::tempdir().unwrap();
    let mut agent = owned::Agent::start("exec sleep 600");
    let mut lease = owned::ended(home.path(), "family")
        .claim(owned::identity("one", "a", SessionRole::Main))
        .unwrap();
    // No guard holds its lock, so nothing proves that this is the agent.
    let process = AgentProcess {
        pid: agent.pid(),
        started: owned::started(agent.pid()),
    };
    owned::run(home.path(), &mut lease, "one", &process);
    unrecorded(home.path(), "b");
    assert_eq!(
        cleared(&owned::computer(home.path())).unwrap(),
        "\
Stopping the agents they left...
These conversations are still protected:
  family  codex a
    Its TUI ended and a process that may be its agent is running.
    brain server release codex a
  family  codex b
    Its TUI ended while starting it. Restarting this computer clears it.
"
    );
    agent.end();
}

/// Held at the first look only: its TUI ends right after it.
#[allow(clippy::unnecessary_wraps)] // The seam's signature.
fn held_once(home: &Path, _: &str) -> Option<bool> {
    Some(fs::File::create_new(home.join("looked")).is_ok())
}

#[test]
fn a_tui_that_ends_between_the_two_looks_is_named_too() {
    let home = tempfile::tempdir().unwrap();
    unrecorded(home.path(), "a");
    let mut computer = owned::computer(home.path());
    computer.lock_held = held_once;
    assert_eq!(
        cleared(&computer).unwrap(),
        "\
These conversations are still protected:
  family  codex a
    Its TUI ended while starting it. Restarting this computer clears it.
"
    );
}

#[test]
fn a_lost_record_is_an_error_with_its_message() {
    let home = tempfile::tempdir().unwrap();
    unrecorded(home.path(), "a");
    fs::remove_file(record_path(home.path(), owned::BOOT)).unwrap();
    let error = cleared(&owned::computer(home.path())).unwrap_err();
    assert_eq!(error.to_string(), RecordError::Lost.to_string());
}
