//! Starting the `rclone rcd` child (plan contract 5.7) and waiting until it
//! answers.

use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Instant;

use serde_json::json;

use super::{DaemonSpec, POLL, READY, RcloneDaemon};
use crate::remote::RemoteError;

/// Why a daemon did not become ready.
pub(super) enum NotReady {
    /// Another daemon holds the socket: ours exited, or another answered.
    Displaced(RemoteError),
    Failed(RemoteError),
}

impl NotReady {
    pub(super) fn into_error(self) -> RemoteError {
        match self {
            Self::Displaced(error) | Self::Failed(error) => error,
        }
    }
}

impl RcloneDaemon {
    /// Waits until our own child answers. Only `core/pid` tells it apart
    /// from a daemon a crashed owner left starting on the same socket.
    pub(super) fn wait_ready(&mut self) -> Result<(), NotReady> {
        let deadline = Instant::now() + READY;
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(NotReady::Displaced(RemoteError::Unavailable(format!(
                    "rclone exited with {status} while starting; see {}",
                    self.state_dir.join("rcd.log").display()
                ))));
            }
            if let Ok(reply) = self.call("core/pid", &json!({})) {
                if reply["pid"].as_u64() == Some(u64::from(self.child.id())) {
                    return Ok(());
                }
                return Err(NotReady::Displaced(RemoteError::Unavailable(format!(
                    "another rclone answered on {}",
                    self.socket.display()
                ))));
            }
            if Instant::now() >= deadline {
                return Err(NotReady::Failed(RemoteError::Unavailable(format!(
                    "rclone did not answer within {READY:?}; see {}",
                    self.state_dir.join("rcd.log").display()
                ))));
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
