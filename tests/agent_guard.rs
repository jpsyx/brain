//! The real guard process, in a real terminal, below a TUI that this test
//! plays: it holds the live lock, and dropping that lock is how a TUI ends.

use std::fs::{File, OpenOptions};
use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use brain::ownership::decision::{GroupEvidence, Observed};
use brain::ownership::guard::{AgentGuard, COMMAND, Guards};
use brain::ownership::process::{ProcessProbe as _, SystemProbe};
use brain::ownership::schema::ownership_dir;
use brain::startup_migration::live::{LiveGuard, scan_live_instances};
use brain::workspace::WorkspaceId;
use fs2::FileExt as _;
use portable_pty::{Child, CommandBuilder, MasterPty, NativePtySystem, PtySize, PtySystem as _};

const BOOT: &str = "00000000-0000-0000-0000-00000000b007";
const NONCE: &str = "one";
/// Longer than a guard needs to notice a request.
const NOTHING_HAPPENS: Duration = Duration::from_millis(400);

enum TuiLock {
    Guard(#[expect(dead_code)] LiveGuard),
    Raw(#[expect(dead_code)] File),
}

struct Launch {
    home: tempfile::TempDir,
    guards: Guards,
    tui: Option<TuiLock>,
    live_path: PathBuf,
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
        let live_path = home.path().join(".cache/brain/live").join(tui.lock_name());
        let tui = if tui_lives {
            Some(TuiLock::Guard(tui))
        } else {
            // A TUI that is killed leaves its file behind.
            drop(tui);
            std::fs::write(&live_path, "{}").unwrap();
            None
        };
        Self::spawn_in_home(home, tui, live_path, script)
    }

    /// Starts a guard under a raw flocked file under `.cache/brain/live/` so
    /// dropping it releases `LOCK_EX` while leaving the file on disk (as after
    /// `SIGKILL`), ready for `scan_live_instances` or another process to lock.
    fn start_crashable(home: tempfile::TempDir, script: &str) -> Self {
        let live_dir = home.path().join(".cache/brain/live");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&live_dir)
            .unwrap();
        let live_path = live_dir.join("tui-99999-crash.lock");
        let tui_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&live_path)
            .unwrap();
        tui_file.lock_exclusive().unwrap();
        Self::spawn_in_home(home, Some(TuiLock::Raw(tui_file)), live_path, script)
    }

    fn spawn_in_home(
        home: tempfile::TempDir,
        tui: Option<TuiLock>,
        live_path: PathBuf,
        script: &str,
    ) -> Self {
        std::fs::create_dir_all(ownership_dir(home.path())).unwrap();
        let guards = Guards::new(home.path(), BOOT);
        guards.create(NONCE).unwrap();
        let guard = AgentGuard {
            program: PathBuf::from(env!("CARGO_BIN_EXE_brain")),
            lock: guards.lock(NONCE),
            live: live_path.clone(),
        };
        let live = File::open(&guard.live).unwrap();
        let pair = NativePtySystem::default()
            .openpty(PtySize::default())
            .unwrap();
        let mut command = CommandBuilder::new(&guard.program);
        command.args(guard.arguments(script));
        let child = pair.slave.spawn_command(command).unwrap();
        Self {
            home,
            guards,
            tui,
            live_path,
            live,
            pid: child.process_id().unwrap(),
            child,
            output: BufReader::new(pair.master.try_clone_reader().unwrap()),
            _terminal: pair.master,
        }
    }

    fn wait_for_file(path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !path.is_file() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(path.is_file(), "timed out waiting for {}", path.display());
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
        "trap '' HUP TERM; echo ready; while :; do sleep 600; done",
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
        let members = launch.members();
        assert!(members.contains(&"brain".to_owned()), "{members:?}");
        assert!(
            members.contains(&"sleep".to_owned()),
            "{script}: {members:?}"
        );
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

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[test]
fn relocking_a_dead_tui_lock_does_not_abandon_surviving_descendants() {
    let home = tempfile::tempdir().unwrap();
    let descendant_ready = home.path().join("descendant-ready");
    let direct_exited = home.path().join("direct-exited");
    // Keep the direct shell's post-"ready" stderr off the PTY so "/bin/sh"
    // reporting SIGHUP to its child cannot leave unread bytes in the master
    // buffer (macOS blocks ttyclose during guard exit until drained).
    let script = format!(
        "desc={desc}; exited={exited}; \
         (trap '' HUP; touch \"$desc\"; exec sleep 600) </dev/null >/dev/null 2>&1 & \
         trap 'touch \"$exited\"; exit 0' HUP; echo ready; exec >/dev/null 2>&1; \
         while :; do sleep 0.05; done",
        desc = shell_quote(&descendant_ready.display().to_string()),
        exited = shell_quote(&direct_exited.display().to_string()),
    );
    let mut launch = Launch::start_crashable(home, &script);
    assert_eq!(launch.line(), "ready");
    Launch::wait_for_file(&descendant_ready);
    assert_eq!(launch.guards.is_held(NONCE), Some(true));

    // Simulate a SIGKILLed TUI: release LOCK_EX while leaving the lock file on disk.
    launch.end_tui();
    Launch::wait_for_file(&direct_exited);

    // Re-acquire LOCK_EX on the dead TUI's lock file (as scan_live_instances does
    // before unlinking) and hold it across GROUP_POLL (1 s). The guard must not
    // mistake the dead TUI for live or release <nonce>.lock while the descendant lives.
    let reaper = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&launch.live_path)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if reaper.try_lock_exclusive().is_ok() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out acquiring LOCK_EX on dead TUI lock"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    std::thread::sleep(Duration::from_millis(1400));
    let members = launch.members();
    assert_eq!(
        launch.guards.is_held(NONCE),
        Some(true),
        "guard must keep holding its lock while a descendant survives (members={members:?})"
    );
    assert!(
        launch.child.try_wait().unwrap().is_none(),
        "guard must not exit while a descendant survives (members={members:?})"
    );
    assert!(members.contains(&"brain".to_owned()), "{members:?}");
    assert!(members.contains(&"sleep".to_owned()), "{members:?}");

    reaper.unlock().unwrap();
    drop(reaper);

    // Reaping the dead TUI lock file via scan_live_instances must see no live
    // instance (no LOCK_SH contention from the guard) and still leave the guard active.
    assert!(scan_live_instances(launch.home.path()).unwrap().is_empty());
    assert!(!launch.live_path.exists());
    assert_eq!(launch.guards.is_held(NONCE), Some(true));

    launch.guards.request_stop(NONCE).unwrap();
    assert!(launch.ends());
}

#[test]
fn a_guard_refusal_exits_125_when_the_pty_master_is_already_closed() {
    let home = tempfile::tempdir().unwrap();
    let tui = LiveGuard::register_tui(home.path(), WorkspaceId::new(), "brain").unwrap();
    let live_path = home.path().join(".cache/brain/live").join(tui.lock_name());
    drop(tui);
    std::fs::write(&live_path, "{}").unwrap();
    std::fs::create_dir_all(ownership_dir(home.path())).unwrap();
    let guards = Guards::new(home.path(), BOOT);
    guards.create(NONCE).unwrap();

    let started = home.path().join("agent-started");
    let guard = AgentGuard {
        program: PathBuf::from(env!("CARGO_BIN_EXE_brain")),
        lock: guards.lock(NONCE),
        live: live_path,
    };
    let pair = NativePtySystem::default()
        .openpty(PtySize::default())
        .unwrap();
    // Close the PTY master before the guard writes its refusal to stderr.
    drop(pair.master);
    let mut command = CommandBuilder::new(&guard.program);
    command.args(guard.arguments(&format!(
        "touch {}; exit 0",
        shell_quote(&started.display().to_string())
    )));
    let mut child = pair.slave.spawn_command(command).unwrap();
    drop(pair.slave);
    let status = child.wait().unwrap();
    assert_eq!(status.exit_code(), 125);
    assert!(!started.exists());
    assert_eq!(guards.is_held(NONCE), Some(false));
}

#[test]
fn a_guard_refusal_exits_125_when_stderr_pipe_is_closed() {
    let (read_end, write_end) = nix::unistd::pipe().unwrap();
    drop(read_end);
    let status = Command::new(env!("CARGO_BIN_EXE_brain"))
        .arg(COMMAND)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(write_end))
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(125));
}
