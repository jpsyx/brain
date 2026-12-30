//! Capture non-interactive fixture commands without pipe backpressure.

#[path = "output_tests.rs"]
mod tests;

use std::fs::File;
use std::io::{self, Read as _, Seek as _};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

struct OwnedChild(Child);

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(super) fn run(command: &mut Command, deadline: Instant, what: &str) -> io::Result<Output> {
    ensure_time(deadline, what)?;
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut child = OwnedChild(
        command
            .stdin(Stdio::null())
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?)
            .spawn()?,
    );
    let status = wait_for_exit(&mut child.0, deadline, what)?;
    Ok(Output {
        status,
        stdout: captured(&mut stdout, deadline, what)?,
        stderr: captured(&mut stderr, deadline, what)?,
    })
}

fn wait_for_exit(child: &mut Child, deadline: Instant, what: &str) -> io::Result<ExitStatus> {
    loop {
        if let Err(error) = ensure_time(deadline, what) {
            let _ = child.kill();
            child.wait()?;
            return Err(error);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        std::thread::sleep(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(5)),
        );
    }
}

fn captured(file: &mut File, deadline: Instant, what: &str) -> io::Result<Vec<u8>> {
    ensure_time(deadline, what)?;
    file.rewind()?;
    let mut bytes = Vec::new();
    let mut chunk = [0; 4_096];
    loop {
        ensure_time(deadline, what)?;
        let count = file.read(&mut chunk)?;
        ensure_time(deadline, what)?;
        if count == 0 {
            return Ok(bytes);
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
}

fn ensure_time(deadline: Instant, what: &str) -> io::Result<()> {
    if Instant::now() >= deadline {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("timed out waiting for {what}"),
        ))
    } else {
        Ok(())
    }
}
