//! TUIs and agents for tests: real processes, real SQLite, real locks.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use fs2::FileExt as _;

use super::decision::{GroupEvidence, Observed};
use super::guard::Guards;
use super::handle::{Home, LaunchIdentity, Ownership};
use super::lease::LaunchLease;
use super::model::{AgentProcess, SessionRole, TuiId, TuiRow};
use super::process::{ProcessProbe as _, SystemProbe};
use super::schema::Record;
pub(crate) use super::test_agent::Agent;
use crate::agent::AgentKind;

include!("../../tests/support/ownership_grant.rs");

pub(crate) const BOOT: &str = "00000000-0000-0000-0000-00000000b007";

#[derive(Clone, Copy, Debug)]
pub(crate) enum WitnessLoss {
    Missing,
    Unreadable,
    Invalid,
    Mismatched,
}

impl WitnessLoss {
    pub(crate) const ALL: [Self; 4] = [
        Self::Missing,
        Self::Unreadable,
        Self::Invalid,
        Self::Mismatched,
    ];

    pub(crate) fn apply(self, home: &Path) {
        use std::os::unix::fs::PermissionsExt as _;

        let path = super::witness::witness_path(home, BOOT);
        match self {
            Self::Missing => std::fs::remove_file(path).unwrap(),
            Self::Unreadable => {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o0)).unwrap();
            }
            Self::Invalid => std::fs::write(path, b"not a note").unwrap(),
            Self::Mismatched => {
                std::fs::write(path, br#"{"schema_version":1,"record":"another:1"}"#).unwrap();
            }
        }
    }
}

pub(crate) fn restore_witness(home: &Path, original: &[u8]) {
    use std::os::unix::fs::PermissionsExt as _;

    let path = super::witness::witness_path(home, BOOT);
    if path.exists() {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(&path, original).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

pub(crate) fn original_witness(home: &Path) -> Vec<u8> {
    std::fs::read(super::witness::witness_path(home, BOOT)).unwrap()
}

/// The record stops naming itself, while its file and note stay the same.
#[derive(Clone, Copy, Debug)]
pub(crate) enum IdentityLoss {
    Changed,
    Removed,
    Repeated,
    Ambiguous,
}

impl IdentityLoss {
    pub(crate) const ALL: [Self; 4] = [
        Self::Changed,
        Self::Removed,
        Self::Repeated,
        Self::Ambiguous,
    ];

    pub(crate) const fn sql(self) -> &'static str {
        match self {
            Self::Changed => "UPDATE meta SET record_id = 'another'",
            Self::Removed => "DELETE FROM meta",
            Self::Repeated => "INSERT INTO meta SELECT record_id FROM meta",
            Self::Ambiguous => "INSERT INTO meta (record_id) VALUES ('another')",
        }
    }

    pub(crate) fn apply(self, home: &Path) {
        edit_record(home, self.sql());
    }
}

/// Put back the one ID that the note still names.
pub(crate) fn restore_identity(home: &Path) {
    let note: serde_json::Value = serde_json::from_slice(&original_witness(home)).unwrap();
    let (id, _) = note["record"].as_str().unwrap().rsplit_once(':').unwrap();
    edit_record(
        home,
        &format!("BEGIN; DELETE FROM meta; INSERT INTO meta (record_id) VALUES ('{id}'); COMMIT"),
    );
}

pub(crate) fn edit_record(home: &Path, sql: &str) {
    rusqlite::Connection::open(super::schema::record_path(home, BOOT))
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

/// This computer as recovery, release and status see it.
pub(crate) fn computer(home: &Path) -> Home {
    Home {
        path: home.to_path_buf(),
        boot_id: BOOT.to_owned(),
        probe: Arc::new(SystemProbe),
        lock_held,
        guard_program: None,
    }
}

pub(crate) fn started(pid: u32) -> Option<String> {
    match SystemProbe.started(pid) {
        Observed::Started(text) => Some(text),
        _ => None,
    }
}

/// `alive` decides whether the TUI's live lock reads as held.
pub(crate) fn tui(workspace: &str, alive: bool, pid: u32) -> TuiRow {
    TuiRow {
        tui_id: TuiId::new(),
        workspace_id: format!("{workspace}-id"),
        workspace_name: workspace.to_owned(),
        brain_version: "0.0.0".to_owned(),
        process: AgentProcess {
            pid,
            started: started(pid),
        },
        live_lock: format!("{workspace}-{}", if alive { "held" } else { "free" }),
        started_at: 1,
        superseded: false,
    }
}

pub(crate) fn ownership(home: &Path, workspace: &str, alive: bool, pid: u32) -> Ownership {
    Ownership::register(computer(home), tui(workspace, alive, pid)).unwrap()
}

/// A TUI that has ended.
pub(crate) fn ended(home: &Path, workspace: &str) -> Ownership {
    ownership(home, workspace, false, ended_pid())
}

#[allow(clippy::unnecessary_wraps)] // The seam's signature.
pub(crate) fn lock_held(_home: &Path, name: &str) -> Option<bool> {
    Some(name.ends_with("held"))
}

pub(crate) fn identity(nonce: &str, id: &str, role: SessionRole) -> LaunchIdentity {
    LaunchIdentity {
        nonce: nonce.to_owned(),
        instance_id: None,
        tab_title: format!("{nonce} tab"),
        role,
        frontend: AgentKind::Codex,
        native_id: Some(id.to_owned()),
    }
}

/// An ID whose process has ended, without signaling any process or group.
pub(crate) fn ended_pid() -> u32 {
    let mut child = Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let status = child.wait().unwrap();
    assert!(status.success(), "ended_pid helper exited with {status}");
    pid
}

/// Record `agent` as the process of the launch `nonce`.
pub(crate) fn run(home: &Path, lease: &mut LaunchLease, nonce: &str, agent: &AgentProcess) {
    lease.mark_spawning().unwrap();
    let record = Record::open(home, BOOT).unwrap();
    let tui = record.launch(nonce).unwrap().unwrap().tui.tui_id;
    assert!(record.record_agent(tui, nonce, agent.pid).unwrap());
    if let Some(started) = &agent.started {
        record
            .record_start_time(tui, nonce, agent.pid, started)
            .unwrap();
    }
}

/// An agent below a stand-in for its guard: this test process holds the lock
/// and ends the agent when asked. `tests/agent_guard.rs` runs the real guard.
pub(crate) struct Guarded {
    pub(crate) pid: u32,
    guard: Option<JoinHandle<()>>,
    finished: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

impl Guarded {
    pub(crate) fn start(home: &Path, lease: &mut LaunchLease, nonce: &str) -> Self {
        let mut agent = Agent::start("exec sleep 600");
        let pid = agent.pid();
        let process = AgentProcess {
            pid,
            started: started(pid),
        };
        run(home, lease, nonce, &process);
        let guards = Guards::new(home, BOOT);
        let lock = std::fs::File::open(guards.lock(nonce)).unwrap();
        lock.try_lock_exclusive().unwrap();
        let finished = Arc::new(AtomicBool::new(false));
        let running = Arc::new(AtomicBool::new(true));
        let (stop, finish) = (guards.stop(nonce), Arc::clone(&finished));
        let ended = Arc::clone(&running);
        let guard = std::thread::spawn(move || {
            while !stop.exists() && !finish.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            agent.end();
            // Before the lock, which is what everybody else waits for.
            ended.store(false, Ordering::SeqCst);
            drop(lock);
        });
        Self {
            pid,
            guard: Some(guard),
            finished,
            running,
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

impl Drop for Guarded {
    fn drop(&mut self) {
        self.finished.store(true, Ordering::SeqCst);
        let _ = self.guard.take().map(JoinHandle::join);
    }
}

#[test]
fn ended_pid_returns_a_reaped_pid_without_signaling_any_process_group() {
    let signals_before = Agent::signals_sent_on_this_thread();
    let pid = ended_pid();
    assert_eq!(
        Agent::signals_sent_on_this_thread(),
        signals_before,
        "ended_pid must not signal an already-reaped process group"
    );
    assert_eq!(SystemProbe.started(pid), Observed::Missing);
    assert_eq!(SystemProbe.group(pid), GroupEvidence::Empty);
}
