use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::*;

struct PartialSpawnTransport {
    child: Option<owned::Agent>,
    may_stop: Arc<AtomicBool>,
    attempts: Arc<AtomicUsize>,
    report_pid: bool,
}

impl AgentTransport for PartialSpawnTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        self.child = Some(owned::Agent::start("exec sleep 600"));
        Err(AgentError::Transport(
            "failed after starting child".to_owned(),
        ))
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        // A dead or unobservable leader does not prove its group is empty.
        false
    }

    fn child_pid(&self) -> Option<u32> {
        self.child
            .as_ref()
            .filter(|_| self.report_pid)
            .map(owned::Agent::pid)
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        if !self.may_stop.load(Ordering::SeqCst) {
            return Err(AgentError::Transport(
                "group exit is unconfirmed".to_owned(),
            ));
        }
        self.child = None;
        Ok(())
    }
}

#[test]
fn a_partial_spawn_with_unconfirmed_exit_retains_its_claim_and_retries_cleanup() {
    partial_spawn_retries(SessionRole::Additional);
}

#[test]
fn a_failed_main_partial_spawn_is_released_only_after_group_exit() {
    partial_spawn_retries(SessionRole::Main);
}

fn partial_spawn_retries(role: SessionRole) {
    for report_pid in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let mine = owner(&home, "brain");
        let may_stop = Arc::new(AtomicBool::new(false));
        let attempts = Arc::new(AtomicUsize::new(0));
        let transport = Box::new(PartialSpawnTransport {
            child: None,
            may_stop: Arc::clone(&may_stop),
            attempts: Arc::clone(&attempts),
            report_pid,
        });
        let (mut controller, result) = start(&mine, transport, role, resume("a"));
        assert!(result.is_err());
        assert!(
            controller.has_pending_cleanup(),
            "a spawn error is not exit proof"
        );
        let row = Record::open(home.path(), owned::BOOT)
            .unwrap()
            .contents()
            .unwrap()
            .owners
            .remove(0)
            .launch;
        assert_eq!(row.native_id.as_deref(), Some("a"));
        assert_eq!(
            row.agent.map(|agent| agent.pid),
            controller.transport.child_pid()
        );
        let bundle = controller
            .active_lifecycle_dir()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        assert!(!bundle.join("lifecycle/grant.json").exists());
        let request = request(
            Arc::clone(&controller.workspace),
            controller.actor.clone(),
            resume("b"),
        )
        .with_session_role(SessionRole::Additional, "Second");
        assert!(controller.launch(&request).is_err());
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert_eq!(states(&home).len(), 2);
        mine.maintain(|_| None).unwrap();
        assert_eq!(states(&home).len(), 1);
        may_stop.store(true, Ordering::SeqCst);
        controller.shutdown().unwrap();
        assert!(states(&home).is_empty());
        assert!(!bundle.exists());
        assert!(!controller.has_pending_cleanup());
    }
}

#[test]
fn a_failed_spawn_retains_bundle_cleanup_until_the_retry_succeeds() {
    failed_spawn_cleanup_retries(SessionRole::Additional);
}

#[test]
fn a_failed_main_bundle_cleanup_retry_releases_instead_of_reserving() {
    failed_spawn_cleanup_retries(SessionRole::Main);
}

fn failed_spawn_cleanup_retries(role: SessionRole) {
    let home = tempfile::tempdir().unwrap();
    let (controller, _, workspace, actor) = controller();
    let mut controller = controller.with_ownership(Some(owner(&home, "brain")));
    controller.transport = child_transport(true);
    let request = request(workspace, actor, resume("a")).with_session_role(role, "A");
    let prepared = controller.prepare_launch(&request).unwrap();
    let lifecycle = prepared
        .spec
        .environment
        .iter()
        .find(|(key, _)| key == "BRAIN_LIFECYCLE_DIR")
        .unwrap()
        .1
        .clone();
    let bundle = std::path::Path::new(&lifecycle).parent().unwrap();
    let blocker = bundle.join("unrecognized");
    std::fs::write(&blocker, "keep until removed").unwrap();
    assert!(controller.spawn_prepared(prepared).is_err());
    assert!(controller.has_pending_cleanup());
    assert_eq!(states(&home).len(), 1);
    std::fs::remove_file(blocker).unwrap();
    controller.shutdown().unwrap();
    assert!(!bundle.exists());
    assert!(states(&home).is_empty());
}

#[test]
fn a_controller_reused_after_shutdown_releases_its_next_launch() {
    let home = tempfile::tempdir().unwrap();
    let (mut controller, result) = start(
        &owner(&home, "brain"),
        child_transport(false),
        SessionRole::Additional,
        resume("a"),
    );
    result.unwrap();
    controller.shutdown().unwrap();
    let request = request(
        Arc::clone(&controller.workspace),
        controller.actor.clone(),
        resume("b"),
    )
    .with_session_role(SessionRole::Additional, "B");
    controller.launch(&request).unwrap();
    controller.shutdown().unwrap();
    assert!(states(&home).is_empty());
    assert!(!controller.transport.is_alive());
}

#[test]
fn an_owned_running_launch_cannot_be_replaced_by_a_second_spawn() {
    let home = tempfile::tempdir().unwrap();
    let mine = owner(&home, "brain");
    let (mut controller, result) = start(
        &mine,
        child_transport(false),
        SessionRole::Additional,
        resume("a"),
    );
    result.unwrap();
    let pid = controller.transport.child_pid();
    let request = request(
        Arc::clone(&controller.workspace),
        controller.actor.clone(),
        resume("b"),
    )
    .with_session_role(SessionRole::Additional, "B");
    assert!(controller.launch(&request).is_err());
    assert_eq!(controller.transport.child_pid(), pid);
    assert_eq!(
        states(&home),
        [
            (Some("a".to_owned()), LaunchState::Running),
            (Some("b".to_owned()), LaunchState::Claimed),
        ]
    );
    mine.maintain(|_| None).unwrap();
    assert_eq!(
        states(&home),
        [(Some("a".to_owned()), LaunchState::Running)]
    );
    controller.shutdown().unwrap();
    assert!(states(&home).is_empty());
}
