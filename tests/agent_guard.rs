//! The real guard process, in a real terminal, below a TUI that this test
//! plays: it holds the live lock, and dropping that lock is how a TUI ends.

use std::fs::File;
use std::io::{BufRead as _, BufReader};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use brain::ownership::decision::{GroupEvidence, Observed};
use brain::ownership::guard::{AgentGuard, Guards};
use brain::ownership::process::{ProcessProbe as _, SystemProbe};
use brain::ownership::schema::ownership_dir;
use brain::startup_migration::live::LiveGuard;
use brain::workspace::WorkspaceId;
use portable_pty::{Child, CommandBuilder, MasterPty, NativePtySystem, PtySize, PtySystem as _};

const BOOT: &str = "00000000-0000-0000-0000-00000000b007";
const NONCE: &str = "one";
/// Longer than a guard needs to notice a request.
const NOTHING_HAPPENS: Duration = Duration::from_millis(400);

struct Launch {
    _home: tempfile::TempDir,
    guards: Guards,
    tui: Option<LiveGuard>,
    /// The live lock once more, to see who else holds it.
    live: File,
    child: Box<dyn Child + Send + Sync>,
    pid: u32,
    /// Closing it is a hangup of its own.
    _terminal: Box<dyn MasterPty + Send>,
    output: BufReader<Box<dyn std::io::Read + Send>>,
}

impl Launch {
    fn start(script: &str) -> Self {
        Self::start_with(script, true)
    }

    fn start_with(script: &str, tui_lives: bool) -> Self {
        let home = tempfile::tempdir().unwrap();
        let tui = LiveGuard::register_tui(home.path(), WorkspaceId::new(), "brain").unwrap();
        std::fs::create_dir_all(ownership_dir(home.path())).unwrap();
        let guards = Guards::new(home.path(), BOOT);
        guards.create(NONCE).unwrap();
        let guard = AgentGuard {
            program: PathBuf::from(env!("CARGO_BIN_EXE_brain")),
            lock: guards.lock(NONCE),
            live: home.path().join(".cache/brain/live").join(tui.lock_name()),
        };
        let mut tui = Some(tui);
        if !tui_lives {
            // A TUI that is killed leaves its file behind.
            drop(tui.take());
            std::fs::write(&guard.live, "{}").unwrap();
        }
        let live = File::open(&guard.live).unwrap();
        let pair = NativePtySystem::default()
            .openpty(PtySize::default())
            .unwrap();
        let mut command = CommandBuilder::new(&guard.program);
        command.args(guard.arguments(script));
        let child = pair.slave.spawn_command(command).unwrap();
        Self {
            _home: home,
            guards,
            tui,
            live,
            pid: child.process_id().unwrap(),
            child,
            output: BufReader::new(pair.master.try_clone_reader().unwrap()),
            _terminal: pair.master,
        }
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        line.trim_end().to_owned()
    }

    fn end_tui(&mut self) {
        drop(self.tui.take());
    }

    fn exit_code(&mut self) -> u32 {
        self.child.wait().unwrap().exit_code()
    }

    /// Whether an update of Brain would find no TUI. A guard may look at the lock
    /// at the same moment, but must not keep it.
    fn live_lock_is_free(&self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if fs2::FileExt::try_lock_exclusive(&self.live).is_ok() {
                return fs2::FileExt::unlock(&self.live).is_ok();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    }

    fn members(&self) -> Vec<String> {
        let members = SystemProbe.members(self.pid).unwrap();
        members.into_iter().map(|(_, name)| name).collect()
    }

    /// Reap the guard, then wait until its group is gone.
    fn ends(&mut self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let _ = self.child.try_wait();
            if SystemProbe.group(self.pid) == GroupEvidence::Empty {
                return self.guards.is_held(NONCE) == Some(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
}

impl Drop for Launch {
    fn drop(&mut self) {
        // The group is this test's own, and exists for as long as it matters.
        if SystemProbe.group(self.pid) != GroupEvidence::Empty {
            let group = nix::unistd::Pid::from_raw(i32::try_from(self.pid).unwrap());
            let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
        }
        let _ = self.child.wait();
    }
}

#[test]
fn an_agent_that_ends_by_itself_takes_its_guard_with_it() {
    let mut launch = Launch::start("echo ready; exit 7");
    assert_eq!(launch.line(), "ready");
    assert_eq!(launch.exit_code(), 7);
    assert!(launch.ends());
}

#[test]
fn a_stop_of_the_whole_group_reaches_the_agent_as_it_does_without_a_guard() {
    let mut launch = Launch::start("trap 'exit 9' HUP; echo ready; while :; do sleep 0.05; done");
    assert_eq!(launch.line(), "ready");
    // What a live TUI sends. This test has not reaped the leader.
    let group = nix::unistd::Pid::from_raw(i32::try_from(launch.pid).unwrap());
    nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGHUP).unwrap();
    assert_eq!(launch.exit_code(), 9);
    assert!(launch.ends());
}

#[test]
fn a_tui_that_ends_hangs_up_on_its_agent() {
    let mut launch = Launch::start("echo ready; exec sleep 600");
    assert_eq!(launch.line(), "ready");
    assert_eq!(launch.guards.is_held(NONCE), Some(true));
    launch.end_tui();
    assert!(launch.ends(), "without any request");
}

#[test]
fn an_agent_that_goes_on_is_stopped_on_request_but_never_under_a_live_tui() {
    for script in [
        "trap '' HUP; echo ready; exec sleep 600",
        "trap '' HUP TERM; echo ready; while :; do sleep 1; done",
        // The agent itself ends. What it started does not.
        "(trap '' HUP; exec sleep 600) </dev/null >/dev/null 2>&1 & echo ready; exec sleep 601",
    ] {
        let mut launch = Launch::start(script);
        assert_eq!(launch.line(), "ready");
        launch.guards.request_stop(NONCE).unwrap();
        std::thread::sleep(NOTHING_HAPPENS);
        assert_eq!(launch.guards.is_held(NONCE), Some(true));
        std::fs::remove_file(launch.guards.stop(NONCE)).unwrap();

        launch.end_tui();
        std::thread::sleep(NOTHING_HAPPENS);
        assert_eq!(launch.guards.is_held(NONCE), Some(true), "{script}");
        assert!(launch.members().contains(&"brain".to_owned()));
        assert!(launch.members().contains(&"sleep".to_owned()));
        assert!(launch.live_lock_is_free());
        launch.guards.request_stop(NONCE).unwrap();
        assert!(launch.ends(), "{script}");
    }
}

#[test]
fn a_guard_whose_tui_is_gone_starts_nothing() {
    let mut launch = Launch::start_with("echo started; exec sleep 600", false);
    let refusal = "brain: this agent was not started: its TUI has ended";
    assert_eq!(launch.line(), refusal);
    assert_eq!(launch.exit_code(), 125);
    assert!(launch.ends());
}

#[test]
fn what_a_killed_guard_leaves_is_not_identified() {
    let mut launch = Launch::start("trap '' HUP; echo ready; sleep 600");
    assert_eq!(launch.line(), "ready");
    // Its own unreaped child, so the ID cannot be anybody else's.
    let guard = nix::unistd::Pid::from_raw(i32::try_from(launch.pid).unwrap());
    nix::sys::signal::kill(guard, nix::sys::signal::Signal::SIGKILL).unwrap();
    launch.child.wait().unwrap();
    assert_eq!(launch.guards.is_held(NONCE), Some(false));
    let left = GroupEvidence::Present {
        leader: Observed::Missing,
    };
    assert_eq!(SystemProbe.group(launch.pid), left);
}
