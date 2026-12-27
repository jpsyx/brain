//! A process for tests that looks like an agent: it leads its own group.

use std::cell::Cell;
use std::io::BufRead as _;
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

thread_local! {
    static SIGNALS_SENT: Cell<usize> = const { Cell::new(0) };
}

/// The group never outlives the test.
pub(crate) struct Agent(pub(crate) Child, bool);

impl Agent {
    pub(crate) fn start(script: &str) -> Self {
        let command = Command::new("/bin/sh")
            .args(["-c", script])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        Self(command.unwrap(), false)
    }

    pub(crate) fn pid(&self) -> u32 {
        self.0.id()
    }

    /// Until the script printed a line.
    pub(crate) fn wait_until_ready(&mut self) {
        let mut line = String::new();
        std::io::BufReader::new(self.0.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
    }

    pub(crate) fn signals_sent_on_this_thread() -> usize {
        SIGNALS_SENT.with(Cell::get)
    }

    pub(crate) fn end(&mut self) {
        self.end_with(|group| {
            SIGNALS_SENT.with(|count| count.set(count.get() + 1));
            let _ = killpg(group, Signal::SIGKILL);
        });
    }

    pub(crate) fn end_with(&mut self, signal_group: impl FnOnce(Pid)) {
        if self.1 {
            return;
        }
        self.1 = true;
        // The test is its parent: until `wait`, the ID cannot be reused. What
        // it left behind keeps the group's ID taken as well.
        signal_group(Pid::from_raw(i32::try_from(self.pid()).unwrap()));
        let _ = self.0.wait();
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.end();
    }
}
