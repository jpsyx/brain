//! Races, crash points and recovery with real processes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use super::decision::{GroupEvidence, Unproven};
use super::handle::{ClaimRefusal, Ownership};
use super::model::{AgentProcess, LaunchState, SessionRole};
use super::process::{ProcessProbe as _, SystemProbe};
use super::recovery::{Judge, Reach, Settled, sweep};
use super::schema::{Record, RecordError, record_path};
use super::test_support::{
    Agent, BOOT, Guarded, computer, ended, identity, lock_held, ownership, run, started, tui,
};

#[test]
fn two_windows_race_for_one_conversation() {
    let home = tempfile::tempdir().unwrap();
    let barrier = std::sync::Barrier::new(2);
    let me = std::process::id();
    let refusals = std::thread::scope(|scope| {
        let race = |workspace: &'static str| {
            let (home, barrier) = (home.path(), &barrier);
            scope.spawn(move || {
                let ownership = ownership(home, workspace, true, me);
                barrier.wait();
                match ownership.claim(identity(workspace, "shared", SessionRole::Main)) {
                    Ok(mut lease) => {
                        lease.mark_spawning().unwrap();
                        None
                    }
                    Err(ClaimRefusal::Open { workspace, .. }) => Some(workspace),
                    Err(other) => panic!("{other:?}"),
                }
            })
        };
        let (left, right) = (race("brain"), race("family"));
        [left.join().unwrap(), right.join().unwrap()]
    });
    assert_eq!(refusals.iter().flatten().count(), 1, "{refusals:?}");
}

#[test]
fn a_leftover_agent_is_stopped_before_its_conversation_is_reused() {
    let home = tempfile::tempdir().unwrap();
    let mut bystander = Agent::start("exec sleep 600");
    let dead = ended(home.path(), "brain");
    let mut old = dead
        .claim(identity("old", "shared", SessionRole::Main))
        .unwrap();
    let left_behind = Guarded::start(home.path(), &mut old, "old");

    let next = ownership(home.path(), "brain", true, std::process::id());
    let lease = next
        .claim(identity("new", "shared", SessionRole::Main))
        .unwrap();
    assert!(!left_behind.is_running());
    assert_eq!(SystemProbe.group(left_behind.pid), GroupEvidence::Empty);
    assert!(
        bystander.0.try_wait().unwrap().is_none(),
        "only the leftover agent was stopped"
    );
    assert!(!computer(home.path()).guards().lock("old").exists());
    drop(lease);
}

#[test]
fn every_crash_point_keeps_what_it_cannot_prove() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let claimed = dead
        .claim(identity("claimed", "a", SessionRole::Main))
        .unwrap();
    std::mem::forget(claimed);
    let mut spawning = dead
        .claim(identity("spawning", "b", SessionRole::Additional))
        .unwrap();
    spawning.mark_spawning().unwrap();
    let mut survivor = Agent::start("sleep 600 >/dev/null & echo ready");
    survivor.wait_until_ready();
    let mut children = dead
        .claim(identity("children", "c", SessionRole::Skill))
        .unwrap();
    let pid = survivor.pid();
    let leader = AgentProcess {
        pid,
        started: Some("then".to_owned()),
    };
    run(home.path(), &mut children, "children", &leader);
    survivor.0.wait().unwrap();

    let mut record = Record::open(home.path(), BOOT).unwrap();
    let computer = computer(home.path());
    let settled = sweep(
        &mut record,
        &computer.judge(),
        Reach::StopIdentified,
        |_| true,
    )
    .unwrap();
    let results = settled
        .iter()
        .map(|(owner, settled)| (owner.launch.launch_nonce.as_str(), *settled))
        .collect::<Vec<_>>();
    assert_eq!(
        results,
        [
            ("claimed", Settled::Cleared),
            ("spawning", Settled::Protected(Unproven::NoProcessRecorded)),
            ("children", Settled::Protected(Unproven::ChildrenRemain)),
        ]
    );
    let members = SystemProbe.members(pid).unwrap();
    assert_eq!(
        members
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>(),
        ["sleep"]
    );
}

#[test]
fn a_closed_main_belongs_to_its_tui_until_that_tui_ends() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let mut main = mine
        .claim(identity("main", "a", SessionRole::Main))
        .unwrap();
    main.mark_spawning().unwrap();
    main.confirm_exit().unwrap();
    main.confirm_exit().unwrap();

    let other = ownership(home.path(), "family", true, std::process::id());
    assert!(matches!(
        other.claim(identity("thief", "a", SessionRole::Main)),
        Err(ClaimRefusal::Open { .. })
    ));
    let mut reopened = mine
        .claim(identity("again", "a", SessionRole::Main))
        .unwrap();
    reopened.mark_spawning().unwrap();
    let mut tab = mine
        .claim(identity("tab", "b", SessionRole::Additional))
        .unwrap();
    tab.mark_spawning().unwrap();
    tab.confirm_exit().unwrap();
    assert!(
        other
            .claim(identity("next", "b", SessionRole::Main))
            .is_ok()
    );
}

#[test]
fn a_running_agent_gets_its_start_time() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let running = Agent::start("sleep 600");
    let mut lease = mine.claim(identity("one", "a", SessionRole::Main)).unwrap();
    lease.mark_spawning().unwrap();
    lease.mark_running(running.pid()).unwrap();
    let record = Record::open(home.path(), BOOT).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let recorded = loop {
        let agent = record.launch("one").unwrap().unwrap().launch.agent.unwrap();
        if agent.started.is_some() || std::time::Instant::now() > deadline {
            break agent;
        }
        std::thread::yield_now();
    };
    assert_eq!(
        recorded,
        AgentProcess {
            pid: running.pid(),
            started: started(running.pid())
        }
    );
}

#[test]
fn a_damaged_record_stops_new_launches() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let path = record_path(home.path(), BOOT);
    // Overwritten in place: still the same file.
    std::fs::write(&path, b"not a database, and long enough to be read as one").unwrap();
    assert!(matches!(
        mine.claim(identity("one", "a", SessionRole::Main)),
        Err(ClaimRefusal::Record(RecordError::Damaged(_)))
    ));
}

#[test]
fn dropping_before_spawn_or_spawn_failure_releases_claim_while_drop_after_spawn_keeps_it() {
    let home = tempfile::tempdir().unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let other = ownership(home.path(), "family", true, std::process::id());

    // Dropping before mark_spawning retains custody until checked cleanup.
    let pre_spawn = mine
        .claim(identity("pre", "a", SessionRole::Additional))
        .unwrap();
    drop(pre_spawn);
    assert!(matches!(
        other.claim(identity("waiting", "a", SessionRole::Additional)),
        Err(ClaimRefusal::Open { .. })
    ));
    mine.maintain(|_| None).unwrap();
    let mut failed = other
        .claim(identity("failed", "a", SessionRole::Additional))
        .unwrap();
    failed.mark_spawning().unwrap();
    assert!(computer(home.path()).guards().lock("failed").exists());
    failed.spawn_failed().unwrap();
    assert!(!computer(home.path()).guards().lock("failed").exists());

    // Dropping after mark_spawning without confirm_exit keeps the claim.
    let mut started_lease = mine
        .claim(identity("started", "a", SessionRole::Additional))
        .unwrap();
    started_lease.mark_spawning().unwrap();
    started_lease.mark_stopping().unwrap();
    drop(started_lease);

    let record = Record::open(home.path(), BOOT).unwrap();
    assert_eq!(
        record.launch("started").unwrap().unwrap().launch.state,
        LaunchState::Stopping
    );
    assert!(matches!(
        other.claim(identity("blocked", "a", SessionRole::Main)),
        Err(ClaimRefusal::Open { .. })
    ));
}

#[test]
fn clear_stopped_sweep_leaves_guarded_agents_running_and_removes_only_idle_dead_tuis() {
    let home = tempfile::tempdir().unwrap();
    let dead_busy = ended(home.path(), "brain");
    let mut busy_lease = dead_busy
        .claim(identity("busy", "a", SessionRole::Main))
        .unwrap();
    let guarded = Guarded::start(home.path(), &mut busy_lease, "busy");

    let dead_idle = ended(home.path(), "family");
    let claimed = dead_idle
        .claim(identity("idle-claim", "b", SessionRole::Additional))
        .unwrap();
    std::mem::forget(claimed);

    let mut record = Record::open(home.path(), BOOT).unwrap();
    let computer = computer(home.path());
    let settled = sweep(&mut record, &computer.judge(), Reach::ClearStopped, |_| {
        true
    })
    .unwrap();
    let summary = settled
        .iter()
        .map(|(owner, settled)| (owner.launch.launch_nonce.as_str(), *settled))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        [
            ("busy", Settled::StillRunning),
            ("idle-claim", Settled::Cleared),
        ]
    );
    assert!(guarded.is_running());

    let contents = record.contents().unwrap();
    let remaining_tuis: Vec<_> = contents.tuis.iter().map(|row| row.tui_id).collect();
    assert_eq!(remaining_tuis, [dead_busy.tui_id()]);
}

#[test]
fn a_lost_record_refuses_claims_and_sweep_without_stopping_leftover_agents() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut old = dead
        .claim(identity("old", "shared", SessionRole::Main))
        .unwrap();
    let guarded = Guarded::start(home.path(), &mut old, "old");

    let next = ownership(home.path(), "family", true, std::process::id());
    let mut record = Record::open(home.path(), BOOT).unwrap();

    // Delete only the database file, leaving .guards intact.
    std::fs::remove_file(record_path(home.path(), BOOT)).unwrap();

    assert!(matches!(
        next.record_file().require_current(),
        Err(RecordError::Lost)
    ));
    assert!(matches!(
        next.claim(identity("new", "shared", SessionRole::Main)),
        Err(ClaimRefusal::Record(RecordError::Lost))
    ));
    let computer = computer(home.path());
    assert!(matches!(
        sweep(
            &mut record,
            &computer.judge(),
            Reach::StopIdentified,
            |_| true
        ),
        Err(RecordError::Lost)
    ));
    assert!(
        guarded.is_running(),
        "a lost record must never stop leftover agents"
    );
}

#[test]
fn guard_program_config_and_unclaimable_placeholders_work() {
    let home = tempfile::tempdir().unwrap();
    let mut host = computer(home.path());
    host.guard_program = Some(PathBuf::from("/usr/local/bin/brain"));
    let row = tui("brain", true, std::process::id());
    let live_lock = row.live_lock.clone();
    let mine = Ownership::register(host, row).unwrap();

    let mut first = mine
        .claim(identity(
            "pending-1",
            "pending-receiver-abc",
            SessionRole::Email,
        ))
        .unwrap();
    let mut second = mine
        .claim(identity(
            "pending-2",
            "pending-receiver-abc",
            SessionRole::Email,
        ))
        .unwrap();
    let guard = first.mark_spawning().unwrap().unwrap();
    assert_eq!(guard.program, PathBuf::from("/usr/local/bin/brain"));
    assert_eq!(guard.lock, mine.home().guards().lock("pending-1"));
    assert_eq!(
        guard.live,
        crate::startup_migration::live::live_dir(home.path()).join(live_lock)
    );
    second.mark_spawning().unwrap();

    let record = Record::open(home.path(), BOOT).unwrap();
    assert_eq!(
        record
            .launch("pending-1")
            .unwrap()
            .unwrap()
            .launch
            .native_id,
        None
    );
    assert_eq!(
        record
            .launch("pending-2")
            .unwrap()
            .unwrap()
            .launch
            .native_id,
        None
    );
}

#[test]
fn a_mid_sweep_record_loss_stops_before_signaling_remaining_leftovers() {
    let home = tempfile::tempdir().unwrap();
    let live = ownership(home.path(), "live", true, std::process::id());
    let mut live_lease = live
        .claim(identity("first", "a", SessionRole::Main))
        .unwrap();
    live_lease.mark_spawning().unwrap();

    let dead = ended(home.path(), "dead");
    let mut old = dead
        .claim(identity("second", "b", SessionRole::Main))
        .unwrap();
    let guarded = Guarded::start(home.path(), &mut old, "second");

    let mut record = Record::open(home.path(), BOOT).unwrap();
    let deleted = AtomicBool::new(false);
    let delete_on_first_probe = |root: &std::path::Path, name: &str| {
        if !deleted.swap(true, Ordering::SeqCst) {
            std::fs::remove_file(record_path(root, BOOT)).unwrap();
        }
        lock_held(root, name)
    };
    let judge = Judge {
        home: home.path(),
        probe: &SystemProbe,
        guards: computer(home.path()).guards(),
        lock_held: &delete_on_first_probe,
    };

    assert!(matches!(
        sweep(&mut record, &judge, Reach::StopIdentified, |_| true),
        Err(RecordError::Lost)
    ));
    assert!(
        guarded.is_running(),
        "mid-sweep record loss must not ask a remaining leftover guard to stop"
    );
}

#[test]
fn a_dead_tuis_reserved_main_is_cleared_for_the_next_tui() {
    let home = tempfile::tempdir().unwrap();
    let dead = ended(home.path(), "brain");
    let mut main = dead
        .claim(identity("old-main", "a", SessionRole::Main))
        .unwrap();
    main.mark_spawning().unwrap();
    main.confirm_exit().unwrap();

    let next = ownership(home.path(), "family", true, std::process::id());
    let mut claimed = next
        .claim(identity("new-main", "a", SessionRole::Main))
        .unwrap();
    claimed.mark_spawning().unwrap();
    let record = Record::open(home.path(), BOOT).unwrap();
    assert!(record.launch("old-main").unwrap().is_none());
    assert!(record.launch("new-main").unwrap().is_some());
}
