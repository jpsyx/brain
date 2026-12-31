//! The controller claims before it spawns and releases after a confirmed exit.

use std::sync::{Arc, Mutex};

use super::*;
use crate::ownership::handle::Ownership;
use crate::ownership::model::{LaunchState, SessionRole};
use crate::ownership::schema::Record;
use crate::ownership::test_support as owned;

/// Starts a real child, so the recorded process is real.
#[derive(Default)]
struct ChildTransport {
    child: Option<owned::Agent>,
    refuse: bool,
    /// What it was asked to start.
    spec: Arc<Mutex<Option<LaunchSpec>>>,
}

fn child_transport(refuse: bool) -> Box<dyn AgentTransport> {
    Box::new(ChildTransport {
        refuse,
        ..ChildTransport::default()
    })
}

impl AgentTransport for ChildTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        *self.spec.lock().unwrap() = Some(spec.clone());
        if self.refuse {
            return Err(AgentError::Transport("spawn failed".to_owned()));
        }
        self.child = Some(owned::Agent::start("exec sleep 600"));
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        self.child.is_some()
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.child = None; // Kills the group and waits.
        Ok(())
    }

    fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(owned::Agent::pid)
    }
}

fn owner(home: &tempfile::TempDir, workspace: &str) -> Ownership {
    owned::ownership(home.path(), workspace, true, std::process::id())
}

fn start(
    ownership: &Ownership,
    transport: Box<dyn AgentTransport>,
    role: SessionRole,
    plan: SessionPlan,
) -> (AgentController, Result<(), AgentError>) {
    let (mut controller, _, workspace, actor) = controller();
    controller.transport = transport;
    let mut controller = controller.with_ownership(Some(ownership.clone()));
    let launch = request(workspace, actor, plan).with_session_role(role, "Taxes");
    let result = controller.launch(&launch);
    (controller, result)
}

fn resume(id: &str) -> SessionPlan {
    SessionPlan::Resume(AgentSession::new(id).unwrap())
}

fn states(home: &tempfile::TempDir) -> Vec<(Option<String>, LaunchState)> {
    let record = Record::open(home.path(), owned::BOOT).unwrap();
    let owners = record.contents().unwrap().owners;
    owners
        .into_iter()
        .map(|owner| (owner.launch.native_id, owner.launch.state))
        .collect()
}

#[test]
fn a_launch_is_recorded_with_its_process_and_released_after_its_exit() {
    let home = tempfile::tempdir().unwrap();
    let (mut controller, result) = start(
        &owner(&home, "brain"),
        child_transport(false),
        SessionRole::Additional,
        resume("a"),
    );
    result.unwrap();
    let record = Record::open(home.path(), owned::BOOT).unwrap();
    let row = record.contents().unwrap().owners.remove(0).launch;
    assert_eq!(
        (row.state, row.tab_title.as_str()),
        (LaunchState::Running, "Taxes")
    );
    assert_eq!(
        row.agent.unwrap().pid,
        controller.transport.child_pid().unwrap()
    );
    controller.shutdown().unwrap();
    assert!(states(&home).is_empty());
}

#[test]
fn the_transport_gets_the_guard_of_this_launch() {
    let home = tempfile::tempdir().unwrap();
    let mut computer = owned::computer(home.path());
    computer.guard_program = Some("/somewhere/brain".into());
    let tui = owned::tui("brain", true, std::process::id());
    let mine = Ownership::register(computer, tui).unwrap();
    let transport = ChildTransport::default();
    let spec = Arc::clone(&transport.spec);
    let (mut controller, result) =
        start(&mine, Box::new(transport), SessionRole::Main, resume("a"));
    result.unwrap();
    let guard = spec.lock().unwrap().take().unwrap().guard.unwrap();
    assert_eq!(guard.program, std::path::Path::new("/somewhere/brain"));
    assert!(guard.lock.is_file(), "it exists before the agent does");
    controller.shutdown().unwrap();
    assert!(!guard.lock.exists());
}

#[test]
fn a_conversation_open_in_another_workspace_starts_nothing() {
    let home = tempfile::tempdir().unwrap();
    let (_first, result) = start(
        &owner(&home, "brain"),
        child_transport(false),
        SessionRole::Main,
        resume("a"),
    );
    result.unwrap();
    let (second, result) = start(
        &owner(&home, "family"),
        child_transport(false),
        SessionRole::Main,
        resume("a"),
    );
    assert_eq!(
        result.unwrap_err(),
        AgentError::ConversationOpen {
            workspace: "brain".to_owned(),
            title: "Taxes".to_owned()
        }
    );
    assert!(!second.transport.is_alive());
    assert!(second.active_bundle.is_none());
    assert_eq!(states(&home).len(), 1);
}

#[test]
fn a_failed_spawn_gives_the_claim_back() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let (_controller, result) = start(
        &mine,
        child_transport(true),
        SessionRole::Additional,
        resume("a"),
    );
    assert_eq!(
        result.unwrap_err(),
        AgentError::Transport("spawn failed".to_owned())
    );
    assert!(states(&home).is_empty());
}

#[test]
fn a_prepared_launch_that_never_starts_gives_the_claim_back() {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let mine = owner(&home, "brain");
    let controller = controller.with_ownership(Some(mine.clone()));
    let launch =
        request(workspace, actor, resume("a")).with_session_role(SessionRole::Main, "Main");
    let prepared = controller.prepare_launch(&launch).unwrap();
    assert_eq!(
        states(&home),
        [(Some("a".to_owned()), LaunchState::Claimed)]
    );
    drop(prepared);
    assert_eq!(
        states(&home),
        [(Some("a".to_owned()), LaunchState::Claimed)]
    );
    mine.maintain(|_| None).unwrap();
    assert!(states(&home).is_empty());
}

#[test]
fn a_closed_main_is_reserved_and_reopens_in_the_same_tui() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let (mut main, result) = start(
        &mine,
        child_transport(false),
        SessionRole::Main,
        resume("a"),
    );
    result.unwrap();
    main.shutdown().unwrap();
    assert_eq!(
        states(&home),
        [(Some("a".to_owned()), LaunchState::Reserved)]
    );
    let (_main, result) = start(
        &mine,
        child_transport(false),
        SessionRole::Main,
        resume("a"),
    );
    result.unwrap();
    assert_eq!(
        states(&home),
        [(Some("a".to_owned()), LaunchState::Running)]
    );
}

#[test]
fn an_agent_that_does_not_stop_keeps_its_claim() {
    let home = tempfile::tempdir().unwrap();
    let transport = Box::new(ShutdownOutcomeTransport {
        recording: Recording::default(),
        outcome: ShutdownOutcome::StillRunning,
    });
    let (mut controller, result) = start(
        &owner(&home, "brain"),
        transport,
        SessionRole::Additional,
        resume("a"),
    );
    result.unwrap();
    controller.shutdown().unwrap_err();
    assert!(controller.has_pending_cleanup());
    assert_eq!(
        states(&home),
        [(Some("a".to_owned()), LaunchState::Stopping)]
    );
}

#[test]
fn a_launch_without_a_role_is_refused_when_ownership_is_on() {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let mut controller = controller.with_ownership(Some(owner(&home, "brain")));
    assert!(matches!(
        controller.launch(&request(workspace, actor, resume("a"))),
        Err(AgentError::OwnershipUnavailable(_))
    ));
    assert!(states(&home).is_empty());
}

#[test]
fn only_an_id_that_is_really_known_is_claimed_before_the_agent_starts() {
    let fresh = SessionPlan::fresh(AgentSession::new("new").unwrap());
    for (kind, accepts) in [
        (AgentKind::Claude, true),
        (AgentKind::Codex, false),
        (AgentKind::Pi, true),
    ] {
        let id = |plan: &SessionPlan, receiver| {
            crate::agent::controller::ownership::known_native_id(kind, plan, receiver)
        };
        assert_eq!(id(&resume("old"), false).as_deref(), Some("old"));
        assert_eq!(id(&resume("old"), true).as_deref(), Some("old"));
        assert_eq!(id(&fresh, false).is_some(), accepts, "{}", kind.as_str());
        assert_eq!(id(&fresh, true), None);
    }
}

mod failures;
mod grant_contention;
mod interactive_stop;
mod record_retry;

mod claim_storage;
mod grant_barrier;
mod prepared_cleanup;
mod privacy;
mod spawn_gate;

#[test]
fn the_hooks_learn_which_record_this_launch_is_in() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let transport = ChildTransport::default();
    let spec = Arc::clone(&transport.spec);
    let (_controller, result) = start(&mine, Box::new(transport), SessionRole::Main, resume("a"));
    result.unwrap();
    let environment = spec.lock().unwrap().take().unwrap().environment;
    let lifecycle = environment
        .iter()
        .find_map(|(name, value)| (name == "BRAIN_LIFECYCLE_DIR").then_some(value))
        .unwrap();
    let grant = std::fs::read(std::path::Path::new(lifecycle).join("grant.json")).unwrap();
    let grant: serde_json::Value = serde_json::from_slice(&grant).unwrap();
    let record = mine.record_file();
    assert_eq!(grant["schema_version"], 2);
    assert_eq!(grant["tui_id"], mine.tui_id().to_string());
    assert_eq!(grant["ownership_db"], record.path.display().to_string());
    assert_eq!(grant["ownership_id"], record.identity);
}
