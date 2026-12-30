//! The common pipe reader for helper replies and agent readiness.

use std::io::{self, Read as _};
use std::os::fd::AsFd as _;
use std::process::ChildStdout;
use std::time::Instant;

use nix::errno::Errno;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};

pub(super) struct Lines {
    pipe: ChildStdout,
    pending: Vec<u8>,
}

impl Lines {
    pub(super) const fn new(pipe: ChildStdout) -> Self {
        Self {
            pipe,
            pending: Vec::new(),
        }
    }

    pub(super) fn next(&mut self, deadline: Instant, what: &str) -> io::Result<String> {
        let mut bytes = [0; 4_096];
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .filter(|remaining| !remaining.is_zero())
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("timed out waiting for {what}"),
                    )
                })?;
            if let Some(newline) = self.pending.iter().position(|byte| *byte == b'\n') {
                let rest = self.pending.split_off(newline + 1);
                let line = std::mem::replace(&mut self.pending, rest);
                return String::from_utf8(line)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
            }

            let mut descriptors = [PollFd::new(self.pipe.as_fd(), PollFlags::POLLIN)];
            let timeout = PollTimeout::try_from(remaining).unwrap_or(PollTimeout::MAX);
            match poll(&mut descriptors, timeout) {
                Ok(0) | Err(Errno::EINTR) => continue,
                Ok(_) => {}
                Err(error) => return Err(io::Error::from_raw_os_error(error as i32)),
            }
            // This is the only reader. Read available bytes without waiting for
            // a newline, then recheck the same deadline before returning a line.
            match self.pipe.read(&mut bytes) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        format!("pipe closed while waiting for {what}"),
                    ));
                }
                Ok(count) => self.pending.extend_from_slice(&bytes[..count]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
}
