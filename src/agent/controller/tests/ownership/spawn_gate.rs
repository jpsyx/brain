//! The opt-in gate may hold a recorded launch, but a broken peer cannot trap it.

use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixListener;
use std::sync::mpsc;
use std::time::Duration;

use crate::agent::controller::ownership::wait_at_test_spawn_gate;

#[test]
fn partial_writes_and_interrupted_io_share_one_gate_deadline() {
    use std::cell::Cell;
    use std::io::{self, ErrorKind};
    use std::time::Instant;

    use crate::agent::controller::ownership::exchange_at_spawn_gate;

    struct Gate<'a>(&'a Cell<u64>);

    impl io::Write for Gate<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let tick = self.0.get();
            self.0.set(tick + 1);
            match tick {
                0 => {
                    assert_eq!(bytes, b"ready");
                    Ok(2)
                }
                1 => Err(ErrorKind::Interrupted.into()),
                _ => {
                    assert_eq!(bytes, b"ady");
                    Ok(3)
                }
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl io::Read for Gate<'_> {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            let tick = self.0.get();
            self.0.set(tick + 1);
            if tick == 3 {
                return Err(ErrorKind::Interrupted.into());
            }
            bytes[0] = b'1';
            Ok(1)
        }
    }

    for seconds in 1..=5 {
        let tick = Cell::new(0);
        let start = Instant::now();
        let deadline = start + Duration::from_secs(seconds);
        let result = exchange_at_spawn_gate(&mut Gate(&tick), deadline, || {
            start + Duration::from_secs(tick.get())
        });
        assert_eq!(tick.get(), seconds, "IO continued past the deadline");
        if seconds < 5 {
            assert_eq!(result.unwrap_err().kind(), ErrorKind::TimedOut);
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn a_test_gate_holds_until_released() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("gate");
    let listener = UnixListener::bind(&path).unwrap();
    let (sent, returned) = mpsc::channel();
    let start = std::thread::spawn(move || {
        wait_at_test_spawn_gate(Some(path.into_os_string()));
        sent.send(()).unwrap();
    });
    let (mut caller, _) = listener.accept().unwrap();
    caller
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut said = [0; 5];
    caller.read_exact(&mut said).unwrap();
    assert_eq!(&said, b"ready");
    assert!(returned.try_recv().is_err());
    caller.write_all(b"1").unwrap();
    returned.recv_timeout(Duration::from_secs(2)).unwrap();
    start.join().unwrap();
}

#[test]
fn a_silent_gate_cannot_hold_a_launch_indefinitely() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("gate");
    let listener = UnixListener::bind(&path).unwrap();
    let (sent, returned) = mpsc::channel();
    let start = std::thread::spawn(move || {
        wait_at_test_spawn_gate(Some(path.into_os_string()));
        let _ = sent.send(());
    });
    let (mut caller, _) = listener.accept().unwrap();
    caller
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    caller.read_exact(&mut [0; 5]).unwrap();
    let finished = returned.recv_timeout(Duration::from_secs(7)).is_ok();
    // A broken implementation is released too, so this negative test is bounded.
    drop(caller);
    start.join().unwrap();
    assert!(finished, "a silent gate kept the launch waiting");
}

#[test]
fn an_absent_or_unreachable_gate_does_nothing() {
    let folder = tempfile::tempdir().unwrap();
    wait_at_test_spawn_gate(None);
    wait_at_test_spawn_gate(Some(folder.path().join("missing").into_os_string()));
}

#[test]
fn spawn_gate_child() {
    use super::*;

    let Some(scenario) = std::env::var_os("BRAIN_TEST_GATE_SCENARIO") else {
        return;
    };
    let home = std::env::var_os("BRAIN_TEST_GATE_HOME").unwrap();
    let mine = owned::ownership(
        std::path::Path::new(&home),
        "brain",
        true,
        std::process::id(),
    );
    let (mut controller, _, workspace, actor) = controller();
    let launch = request(workspace, actor, resume("gate-session"));
    if scenario == "unowned" {
        controller.launch(&launch).unwrap();
    } else if scenario == "refused" {
        controller = controller.with_ownership(Some(mine));
        assert!(controller.launch(&launch).is_err());
    } else {
        controller = controller.with_ownership(Some(mine));
        controller
            .launch(&launch.with_session_role(SessionRole::Main, "Main"))
            .unwrap();
    }
    controller.shutdown().unwrap();
}

#[test]
fn only_a_successfully_recorded_launch_reaches_the_gate() {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    for scenario in ["recorded", "unowned", "refused"] {
        let folder = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let path = folder.path().join("gate");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "agent::controller::tests::ownership::spawn_gate::spawn_gate_child",
            ])
            .env("BRAIN_TEST_GATE_SCENARIO", scenario)
            .env("BRAIN_TEST_GATE_HOME", home.path())
            .env("BRAIN_TEST_SPAWN_GATE", &path)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut reached = false;
        let mut recorded = false;
        let status = loop {
            if let Ok((mut caller, _)) = listener.accept() {
                caller
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                caller.read_exact(&mut [0; 5]).unwrap();
                reached = true;
                recorded = super::states(&home)
                    == [(
                        Some("gate-session".to_owned()),
                        super::LaunchState::Spawning,
                    )];
                caller.write_all(b"1").unwrap();
            }
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                break child.wait().unwrap();
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(
            status.success(),
            "{scenario}: child did not finish successfully"
        );
        assert_eq!(reached, scenario == "recorded", "{scenario}");
        assert_eq!(recorded, scenario == "recorded", "{scenario}");
    }
}
