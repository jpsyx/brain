//! Starting the `rclone rcd` child (plan contract 5.7) and waiting until it
//! answers.

use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{DaemonSpec, POLL, RcloneDaemon};
use crate::remote::RemoteError;

/// How long `start` waits for the first successful `rc/noop`.
const READY: Duration = Duration::from_secs(10);

impl RcloneDaemon {
    pub(super) fn wait_ready(&mut self) -> Result<(), RemoteError> {
        let deadline = Instant::now() + READY;
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(RemoteError::Unavailable(format!(
                    "rclone exited with {status} while starting; see {}",
                    self.state_dir.join("rcd.log").display()
                )));
            }
            if self.call("rc/noop", &json!({})).is_ok() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(RemoteError::Unavailable(format!(
                    "rclone did not answer within {READY:?}; see {}",
                    self.state_dir.join("rcd.log").display()
                )));
            }
            thread::sleep(POLL);
        }
    }
}

/// The child's command line. Credentials travel only in its environment.
pub(super) fn command(spec: &DaemonSpec, socket: &Path, state_dir: &Path) -> Command {
    let mut command = Command::new(&spec.rclone);
    command
        .arg("rcd")
        .arg("--rc-addr")
        .arg(format!("unix://{}", socket.display()))
        .arg("--rc-no-auth")
        .args(["--rc-job-expire-duration", "10m"])
        .arg("--log-file")
        .arg(state_dir.join("rcd.log"))
        .args(["--log-level", "NOTICE"])
        .envs(spec.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}
