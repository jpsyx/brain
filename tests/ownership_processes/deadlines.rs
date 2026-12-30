//! A watchdog lets a broken reader fail without stranding its fixture child.

use std::io;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::{Lines, agent_ready, helper_answer};

struct Fixture(Option<Child>);

impl Fixture {
    fn stop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            child.wait().unwrap();
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop();
    }
}

type Reader = fn(&mut Lines, Instant) -> io::Result<()>;

fn reply(output: &mut Lines, deadline: Instant) -> io::Result<()> {
    helper_answer(output, deadline).map(|_| ())
}

fn expect_timeout(script: &str, read: Reader, context: &str) {
    let child = Command::new("/bin/sh")
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut fixture = Fixture(Some(child));
    let output = fixture.0.as_mut().unwrap().stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut output = Lines::new(output);
        let result = read(&mut output, Instant::now() + Duration::from_millis(100));
        send.send(result).unwrap();
        // Keep the pipe open until the test has stopped its child.
        output
    });
    let observed = receive.recv_timeout(Duration::from_secs(2));
    let still_live = fixture.0.as_mut().unwrap().try_wait().unwrap().is_none();
    fixture.stop();
    drop(reader.join().unwrap());

    assert!(
        still_live,
        "the fixture must not supply EOF instead of timing out"
    );
    let error = observed
        .expect("the reader exceeded its 100 ms deadline")
        .expect_err("a live child without the expected line must time out");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(error.to_string().contains(context), "{error}");
}

#[test]
fn a_silent_helper_reply_has_a_deadline() {
    expect_timeout("read finish", reply, "TUI helper reply");
}

#[test]
fn a_silent_agent_readiness_has_a_deadline() {
    expect_timeout("read finish", agent_ready, "agent readiness");
}

#[test]
fn an_incomplete_helper_line_cannot_extend_its_deadline() {
    expect_timeout(
        "printf 'helper: ready'; read finish",
        reply,
        "TUI helper reply",
    );
}

#[test]
fn an_incomplete_agent_line_cannot_extend_its_deadline() {
    expect_timeout("printf up; read finish", agent_ready, "agent readiness");
}

#[test]
fn harness_noise_cannot_extend_the_reply_deadline() {
    expect_timeout(
        "while :; do printf 'noise\\n'; done",
        reply,
        "TUI helper reply",
    );
}
