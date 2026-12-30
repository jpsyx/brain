//! The watchdog releases a silent fixture even when its wait is broken.

use std::io::{self, Write as _};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::{OwnedChild, captured, run, wait_for_exit};

#[test]
fn a_silent_child_times_out_and_is_reaped() {
    let mut child = OwnedChild(
        Command::new("/bin/sh")
            .args(["-c", "read finish"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut release = child.0.stdin.take().unwrap();
    let (send, receive) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = wait_for_exit(
            &mut child.0,
            Instant::now() + Duration::from_millis(100),
            "silent fixture",
        );
        let reaped = child.0.try_wait().unwrap().is_some();
        drop(child);
        send.send((result, reaped)).unwrap();
    });
    let observed = receive.recv_timeout(Duration::from_secs(2));
    // A broken wait still owns its child. Release it before joining or failing.
    let _ = writeln!(release, "finish");
    drop(release);
    worker.join().unwrap();

    let (result, reaped) = observed.expect("child wait exceeded its 100 ms deadline");
    let error = result.expect_err("a silent live child must time out");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(error.to_string().contains("silent fixture"), "{error}");
    assert!(
        reaped,
        "the timed-out child must be reaped before returning"
    );
}

#[test]
fn an_expired_budget_cannot_return_buffered_output() {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(b"already printed").unwrap();
    let error = captured(&mut file, Instant::now(), "capture fixture")
        .expect_err("output capture shares the command's deadline");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(error.to_string().contains("capture fixture"), "{error}");
}

#[test]
fn captures_both_streams_and_a_nonzero_exit() {
    let output = run(
        Command::new("/bin/sh").args([
            "-c",
            "printf 'standard output\\n'; printf 'standard error\\n' >&2; exit 7",
        ]),
        Instant::now() + Duration::from_secs(2),
        "capture fixture",
    )
    .unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.stdout, b"standard output\n");
    assert_eq!(output.stderr, b"standard error\n");
}
