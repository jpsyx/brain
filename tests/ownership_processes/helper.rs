//! A TUI process that does one step at a time, and the test's end of it.

#[path = "deadlines.rs"]
mod deadlines;
#[path = "pipe.rs"]
mod pipe;

use std::io::{self, BufRead as _, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Instant;

use super::WAIT;
use brain::ownership::handle::{ClaimRefusal, Ownership};
use brain::ownership::model::{AgentProcess, TuiId, TuiRow};
use brain::ownership::schema::RecordError;
use brain::startup_migration::live::LiveGuard;
use brain::workspace::WorkspaceId;
use pipe::Lines;

const HOME: &str = "BRAIN_TEST_OWNERSHIP_HOME";
const WORKSPACE: &str = "BRAIN_TEST_OWNERSHIP_WORKSPACE";
/// The test harness prints lines of its own.
const MARK: &str = "helper: ";
/// Ends with its TUI, like the real ones.
const AGENT: &str = "echo up; exec sleep 600";
/// Outlives its TUI, so that the next one has something to stop.
const STUBBORN: &str = "trap '' HUP; echo up; exec sleep 600";

/// A live TUI of `workspace` in this process.
pub fn own(home: &Path, workspace: &str) -> Result<(LiveGuard, Ownership), RecordError> {
    let id = WorkspaceId::new();
    let live = LiveGuard::register_tui(home, id, workspace).unwrap();
    let row = TuiRow {
        tui_id: TuiId::new(),
        workspace_id: id.to_string(),
        workspace_name: workspace.to_owned(),
        brain_version: "0.0.0".to_owned(),
        process: AgentProcess {
            pid: std::process::id(),
            started: None,
        },
        live_lock: live.lock_name().to_owned(),
        started_at: 1,
        superseded: false,
    };
    let mut computer = super::computer(home);
    computer.guard_program = Some(env!("CARGO_BIN_EXE_brain").into());
    Ok((live, Ownership::register(computer, row)?))
}

pub struct Tui {
    home: PathBuf,
    child: Child,
    commands: ChildStdin,
    answers: Lines,
    agent: Option<u32>,
}

impl Tui {
    pub fn start(home: &Path, workspace: &str) -> Self {
        let (tui, answer) = Self::begin(home, workspace);
        assert_eq!(answer, "ready");
        tui
    }

    /// A TUI that may not open, and what it says about that.
    pub fn refused(home: &Path, workspace: &str) -> String {
        Self::begin(home, workspace).1
    }

    fn begin(home: &Path, workspace: &str) -> (Self, String) {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["helper_process", "--exact", "--ignored", "--nocapture"])
            .env(HOME, home)
            .env(WORKSPACE, workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut tui = Self {
            home: home.to_path_buf(),
            commands: child.stdin.take().unwrap(),
            answers: Lines::new(child.stdout.take().unwrap()),
            child,
            agent: None,
        };
        let answer = tui.answer();
        (tui, answer)
    }

    pub fn send(&mut self, command: &str) {
        writeln!(self.commands, "{command}").unwrap();
    }

    pub fn answer(&mut self) -> String {
        let answer = helper_answer(&mut self.answers, Instant::now() + WAIT).unwrap();
        if let Some(pid) = answer.strip_prefix("agent ") {
            self.agent = pid.parse().ok();
        }
        answer
    }

    pub fn ask(&mut self, command: &str) -> String {
        self.send(command);
        self.answer()
    }

    pub const fn agent(&self) -> Option<u32> {
        self.agent
    }

    /// As a crash does it: no cleanup, and the agent goes on.
    pub fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

fn helper_answer(answers: &mut Lines, deadline: Instant) -> io::Result<String> {
    loop {
        let line = answers.next(deadline, "TUI helper reply")?;
        // The harness may leave its own text in front, without a newline.
        if let Some((_, answer)) = line.split_once(MARK) {
            return Ok(answer.trim_end().to_owned());
        }
    }
}

fn agent_ready(output: &mut Lines, deadline: Instant) -> io::Result<()> {
    let line = output.next(deadline, "agent readiness")?;
    if line == "up\n" {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("expected agent readiness, found {line:?}"),
        ))
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // The guard of a stubborn agent ends it, so nothing here needs its ID.
        let _ = super::computer(&self.home).clear_all();
    }
}

fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{MARK}{text}").unwrap();
    out.flush().unwrap();
}

/// The helper process: one command per line, one answer each.
#[allow(clippy::zombie_processes)] // The test or the next TUI ends the agents.
pub fn run() {
    let Some(home) = std::env::var_os(HOME) else {
        return;
    };
    let workspace = std::env::var(WORKSPACE).unwrap();
    let home = Path::new(&home);
    let (_live, ownership) = match own(home, &workspace) {
        Ok(owned) => owned,
        Err(error) => return say(&error.to_string()),
    };
    let mut leases = Vec::new();
    let mut guard = None;
    say("ready");
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let words: Vec<_> = line.split(' ').collect();
        match words[..] {
            ["claim", nonce, id] => match ownership.claim(super::identity(nonce, id)) {
                Ok(lease) => {
                    leases.push(lease);
                    say("claimed");
                }
                Err(ClaimRefusal::Open { workspace, .. }) => say(&format!("open {workspace}")),
                Err(ClaimRefusal::Record(error)) => say(&error.to_string()),
                Err(other) => say(&format!("refused {other:?}")),
            },
            ["spawning"] => {
                guard = leases.last_mut().unwrap().mark_spawning().unwrap();
                say("spawning");
            }
            ["agent" | "stubborn"] => {
                let guard = guard.take().unwrap();
                let mut agent = Command::new(&guard.program)
                    .args(guard.arguments(if line == "agent" { AGENT } else { STUBBORN }))
                    .process_group(0)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap();
                leases.last().unwrap().mark_running(agent.id()).unwrap();
                wait_for_agent(home, &mut agent);
                say(&format!("agent {}", agent.id()));
            }
            ["stopping"] => {
                leases.last().unwrap().mark_stopping().unwrap();
                say("stopping");
            }
            ["leave"] => {
                leases.clear();
                ownership.leave().unwrap();
                say("left");
            }
            _ => panic!("unknown command {line}"),
        }
    }
}

/// Until it runs, below its guard, and its start time is recorded.
fn wait_for_agent(home: &Path, agent: &mut Child) {
    // A guard holds its lock before it starts an agent.
    let deadline = Instant::now() + WAIT;
    let mut output = Lines::new(agent.stdout.take().unwrap());
    agent_ready(&mut output, deadline).unwrap();
    super::wait_until("the agent's start time", deadline, || {
        super::contents(home)
            .owners
            .iter()
            .filter_map(|owner| owner.launch.agent.as_ref())
            .any(|found| found.pid == agent.id() && found.started.is_some())
    });
}
