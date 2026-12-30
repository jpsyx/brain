//! Separate TUI processes on one ownership record: competing claims, crash
//! points and late writers.
//!
//! A helper is this test binary again. It holds a real live lock and a real
//! claim, so killing it is what a crashed TUI looks like.

#[path = "ownership_processes/commands.rs"]
mod commands;
#[path = "ownership_processes/helper.rs"]
mod helper;
#[path = "ownership_processes/output.rs"]
mod output;

use std::path::Path;
use std::time::{Duration, Instant};

use brain::agent::AgentKind;
use brain::ownership::handle::{ClaimRefusal, Home, LaunchIdentity};
use brain::ownership::model::{LaunchState, NativeConversation, SessionRole};
use brain::ownership::release::Reason;
use brain::ownership::schema::{Record, record_path};
use brain::ownership::store::Contents;
use brain::startup_migration::live;
use helper::{Tui, own};

const WAIT: Duration = Duration::from_secs(20);

fn computer(home: &Path) -> Home {
    Home::new(home.to_path_buf(), live::lock_held).unwrap()
}

fn contents(home: &Path) -> Contents {
    Record::open_read_only(home, &computer(home).boot_id)
        .unwrap()
        .unwrap()
        .contents()
        .unwrap()
}

fn identity(nonce: &str, id: &str) -> LaunchIdentity {
    LaunchIdentity {
        nonce: nonce.to_owned(),
        instance_id: None,
        tab_title: "Main".to_owned(),
        role: SessionRole::Main,
        frontend: AgentKind::Codex,
        native_id: Some(id.to_owned()),
    }
}

/// Whether a process still exists, dead children of this test aside.
fn runs(pid: u32) -> bool {
    let output = output::run(
        std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]),
        Instant::now() + WAIT,
        "process-state probe",
    )
    .unwrap();
    let state = String::from_utf8_lossy(&output.stdout);
    !state.trim().is_empty() && !state.trim_start().starts_with('Z')
}

fn wait_until(what: &str, deadline: Instant, mut done: impl FnMut() -> bool) {
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn one_of_two_processes_wins_each_conversation() {
    let home = tempfile::tempdir().unwrap();
    let mut brain = Tui::start(home.path(), "brain");
    let mut family = Tui::start(home.path(), "family");

    // Each of them first, one after the other.
    assert_eq!(brain.ask("claim n1 a"), "claimed");
    assert_eq!(family.ask("claim n2 a"), "open brain");
    assert_eq!(family.ask("claim n3 b"), "claimed");
    assert_eq!(brain.ask("claim n4 b"), "open family");

    // Then both at once. Whoever wins, the loser is told who did.
    for round in 0..40 {
        brain.send(&format!("claim brain-{round} shared-{round}"));
        family.send(&format!("claim family-{round} shared-{round}"));
        let answers = [brain.answer(), family.answer()];
        assert!(
            answers == ["claimed", "open brain"] || answers == ["open family", "claimed"],
            "{answers:?}"
        );
    }
    assert_eq!(contents(home.path()).owners.len(), 42);
}

#[test]
fn a_killed_tui_keeps_exactly_what_cannot_be_proven() {
    for (steps, state, reason) in [
        (&["claim n1 a"][..], LaunchState::Claimed, None),
        (
            &["claim n1 a", "spawning"],
            LaunchState::Spawning,
            Some(Reason::RestartNeeded),
        ),
        (
            &["claim n1 a", "spawning", "stubborn"],
            LaunchState::Running,
            Some(Reason::AgentRunning),
        ),
        (
            &["claim n1 a", "spawning", "stubborn", "stopping"],
            LaunchState::Stopping,
            Some(Reason::AgentRunning),
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let mut tui = Tui::start(home.path(), "brain");
        for step in steps {
            tui.ask(step);
        }
        let agent = tui.agent();
        assert_eq!(
            computer(home.path()).stuck().unwrap(),
            [],
            "its TUI is alive"
        );
        tui.kill();
        assert_eq!(contents(home.path()).owners[0].launch.state, state);

        let stuck = computer(home.path()).stuck().unwrap();
        let reasons: Vec<_> = stuck.iter().map(|session| session.reason).collect();
        assert_eq!(reasons, reason.into_iter().collect::<Vec<_>>(), "{state:?}");
        if let Some(pid) = agent {
            assert!(runs(pid), "looking must not stop it");
        }

        // The next TUI of the workspace, as at its start.
        let (_live, next) = own(home.path(), "brain").unwrap();
        let claim = next.claim(identity("n2", "a"));
        if state == LaunchState::Spawning {
            assert!(matches!(claim, Err(ClaimRefusal::Protected { .. })));
            assert_eq!(contents(home.path()).owners.len(), 1);
            continue;
        }
        let _claim = claim.unwrap_or_else(|refusal| panic!("{state:?}: {refusal:?}"));
        assert!(agent.is_none_or(|pid| !runs(pid)), "one writer at a time");
    }
}

/// Nothing of the old boot can run after a restart, so a record and a note of
/// another boot are what a restarted computer finds.
fn restart_computer(home: &Path) {
    const EARLIER: &str = "00000000-0000-0000-0000-000000000001";
    let boot = computer(home).boot_id;
    let note = |boot: &str| home.join(format!(".config/brain/ownership/{boot}.json"));
    std::fs::rename(note(&boot), note(EARLIER)).unwrap();
    let record = record_path(home, &boot);
    if record.exists() {
        std::fs::rename(record, record_path(home, EARLIER)).unwrap();
    }
}

#[test]
fn a_restart_of_the_computer_frees_an_unprovable_claim() {
    let home = tempfile::tempdir().unwrap();
    let mut tui = Tui::start(home.path(), "brain");
    tui.ask("claim n1 a");
    tui.ask("spawning");
    tui.kill();
    let (_live, next) = own(home.path(), "brain").unwrap();
    assert!(next.claim(identity("n2", "a")).is_err());
    drop(next);

    restart_computer(home.path());
    let (_live, next) = own(home.path(), "brain").unwrap();
    assert!(next.claim(identity("n3", "a")).is_ok());
}

/// The case that a record which rebuilds itself gets wrong: between the loss and
/// the moment its owner notices, a fresh process would find an empty record.
#[test]
fn a_fresh_process_cannot_claim_after_the_record_was_lost() {
    type Loss = fn(&Path);
    let deleted: Loss = |record| std::fs::remove_file(record).unwrap();
    let replaced: Loss = |record| {
        let copy = record.with_extension("copy");
        std::fs::copy(record, &copy).unwrap();
        std::fs::rename(copy, record).unwrap();
    };
    let cache_deleted: Loss = |record| std::fs::remove_dir_all(record.parent().unwrap()).unwrap();
    for lose in [deleted, replaced, cache_deleted] {
        let home = tempfile::tempdir().unwrap();
        let mut owner = Tui::start(home.path(), "brain");
        for step in ["claim n1 a", "spawning", "agent"] {
            owner.ask(step);
        }
        let agent = owner.agent().unwrap();
        // This one ended while starting an agent, so it can never say what runs.
        let mut uncertain = Tui::start(home.path(), "work");
        uncertain.ask("claim n2 b");
        uncertain.ask("spawning");
        uncertain.kill();
        let mut waiting = Tui::start(home.path(), "family");

        let record = record_path(home.path(), &computer(home.path()).boot_id);
        lose(&record);
        let folder = record.parent().unwrap();
        let left = (folder.exists(), std::fs::read(&record).ok());
        let lost = "Brain lost its record of running conversations.";
        for id in ["a", "b", "c"] {
            assert!(waiting.ask(&format!("claim n3 {id}")).starts_with(lost));
        }
        assert!(Tui::refused(home.path(), "fresh").starts_with(lost));
        assert!(owner.ask("claim n3 c").starts_with(lost));
        // Nothing was put back, nothing was stopped, and the agent goes on.
        assert_eq!((folder.exists(), std::fs::read(&record).ok()), left);
        assert!(runs(agent));

        restart_computer(home.path());
        assert_eq!(
            Tui::start(home.path(), "fresh").ask("claim n3 a"),
            "claimed"
        );
    }
}

#[test]
fn late_writes_of_a_replaced_launch_change_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mut old = Tui::start(home.path(), "brain");
    for step in ["claim n1 a", "spawning", "agent"] {
        old.ask(step);
    }
    let pid = old.agent().unwrap();
    let before = contents(home.path()).owners.remove(0);
    old.kill();

    let mut new = Tui::start(home.path(), "family");
    assert_eq!(new.ask("claim n2 a"), "claimed");
    new.ask("spawning");
    new.ask("agent");
    wait_until("the new agent's start time", Instant::now() + WAIT, || {
        let owners = contents(home.path()).owners;
        owners[0]
            .launch
            .agent
            .as_ref()
            .is_some_and(|agent| agent.started.is_some())
    });
    let owned = contents(home.path());

    // Everything the old TUI, its hooks or a slow recovery could still send.
    let mut record = Record::open(home.path(), &computer(home.path()).boot_id).unwrap();
    let (tui, nonce) = (before.launch.tui_id, before.launch.launch_nonce.as_str());
    let conversation = NativeConversation {
        frontend: AgentKind::Codex,
        native_id: "a".to_owned(),
    };
    assert!(!record.advance(tui, nonce, LaunchState::Stopping).unwrap());
    assert!(!record.record_agent(tui, nonce, pid).unwrap());
    record.record_start_time(tui, nonce, pid, "then").unwrap();
    assert!(!record.release(tui, nonce).unwrap());
    assert!(!record.clear(nonce, before.launch.revision).unwrap());
    // The right launch and an old view of it.
    assert!(!record.clear("n2", 1).unwrap());
    // Another TUI's launch.
    assert!(!record.release(tui, "n2").unwrap());
    assert_eq!(contents(home.path()), owned);
    let holder = record.owner_of(&conversation).unwrap().unwrap();
    assert_eq!(holder.launch.launch_nonce, "n2");
}

#[test]
fn a_tui_that_ends_normally_leaves_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mut tui = Tui::start(home.path(), "brain");
    assert_eq!(tui.ask("claim n1 a"), "claimed");
    assert_eq!(tui.ask("leave"), "left");
    assert_eq!(contents(home.path()), Contents::default());
}

/// Not a test of its own: the body of a helper process.
#[test]
#[ignore = "started by the tests above"]
fn helper_process() {
    helper::run();
}
