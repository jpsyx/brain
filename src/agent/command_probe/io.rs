//! Nonblocking direct-exec probe I/O with process-group ownership and cleanup.

#[cfg(test)]
use std::io::Read as _;
use std::{
    io::{ErrorKind, Write as _},
    os::{
        fd::{AsFd as _, AsRawFd as _, RawFd},
        unix::process::CommandExt as _,
    },
    path::Path,
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use nix::{
    errno::Errno,
    fcntl::{FcntlArg, OFlag, fcntl},
    poll::{PollFd, PollFlags, PollTimeout, poll},
    sys::signal::{Signal, killpg},
    unistd::Pid,
};

use super::{CancelToken, ProbeOutput, ProbeRunError};

const POLL_SLICE: Duration = Duration::from_millis(25);
const REAP_SLICE: Duration = Duration::from_millis(5);
const CLEANUP_REAP_BUDGET: Duration = Duration::from_millis(50);
const READ_CHUNK_BYTES: usize = 8 * 1_024;

pub(super) struct ProbeSpec<'a> {
    pub(super) executable: &'a Path,
    pub(super) args: &'a [String],
    pub(super) cwd: &'a Path,
    pub(super) environment: &'a [(String, String)],
    pub(super) stdin: Option<&'a [u8]>,
    pub(super) stream_limit: usize,
}

struct StreamBuffer {
    bytes: Vec<u8>,
    valid_utf8_len: usize,
    limit: usize,
}

impl StreamBuffer {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(limit.min(READ_CHUNK_BYTES)),
            valid_utf8_len: 0,
            limit,
        }
    }

    fn max_read(&self) -> usize {
        self.limit
            .saturating_sub(self.bytes.len())
            .saturating_add(1)
            .min(READ_CHUNK_BYTES)
    }

    fn push(&mut self, chunk: &[u8]) -> Result<(), ProbeRunError> {
        if self.bytes.len().saturating_add(chunk.len()) > self.limit {
            return Err(ProbeRunError::OutputLimitExceeded);
        }
        self.bytes.extend_from_slice(chunk);
        match std::str::from_utf8(&self.bytes[self.valid_utf8_len..]) {
            Ok(_) => self.valid_utf8_len = self.bytes.len(),
            Err(error) => {
                self.valid_utf8_len += error.valid_up_to();
                if error.error_len().is_some() {
                    return Err(ProbeRunError::Capture);
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<String, ProbeRunError> {
        if self.valid_utf8_len != self.bytes.len() {
            return Err(ProbeRunError::Capture);
        }
        String::from_utf8(self.bytes).map_err(|_| ProbeRunError::Capture)
    }
}

struct ChildGroupGuard {
    child: Child,
    pgid: Option<Pid>,
    reaped: bool,
}

impl ChildGroupGuard {
    fn new(child: Child) -> Self {
        let pgid = i32::try_from(child.id()).ok().map(Pid::from_raw);
        Self {
            child,
            pgid,
            reaped: false,
        }
    }

    fn terminate_and_reap(&mut self, budget: Duration) {
        // Signal the owned process group before reaping the leader so the OS
        // cannot recycle the PID/PGID while killing descendants holding pipes.
        if !self.reaped {
            if let Some(pgid) = self.pgid
                && killpg(pgid, Signal::SIGKILL).is_err()
            {
                let _ = self.child.kill();
            } else if self.pgid.is_none() {
                let _ = self.child.kill();
            }
        }
        let deadline = Instant::now().checked_add(budget);
        while !self.reaped {
            match self.child.try_wait() {
                Ok(Some(_)) => self.reaped = true,
                Ok(None) if deadline.is_some_and(|end| Instant::now() >= end) => break,
                Ok(None) => thread::sleep(REAP_SLICE),
                Err(_) => break,
            }
        }
    }

    fn wait_for_exit(
        &mut self,
        deadline: Instant,
        cancel: &CancelToken,
    ) -> Result<ExitStatus, ProbeRunError> {
        loop {
            match self.child.try_wait().map_err(|_| ProbeRunError::Wait)? {
                Some(status) => {
                    self.reaped = true;
                    return Ok(status);
                }
                None if cancel.is_cancelled() => return Err(ProbeRunError::Cancelled),
                None => {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(ProbeRunError::TimedOut);
                    }
                    thread::sleep(deadline.saturating_duration_since(now).min(REAP_SLICE));
                }
            }
        }
    }
}

impl Drop for ChildGroupGuard {
    fn drop(&mut self) {
        // Never signal `killpg` after `self.reaped`: once the leader is reaped,
        // the OS may immediately recycle its PID/PGID for an unrelated process.
        if !self.reaped {
            self.terminate_and_reap(CLEANUP_REAP_BUDGET);
        }
    }
}

fn set_nonblocking(fd: RawFd) -> Result<(), ProbeRunError> {
    let flags = fcntl(fd, FcntlArg::F_GETFL).map_err(|_| ProbeRunError::Capture)?;
    let updated = OFlag::from_bits_truncate(flags) | OFlag::O_NONBLOCK;
    fcntl(fd, FcntlArg::F_SETFL(updated)).map_err(|_| ProbeRunError::Capture)?;
    Ok(())
}

fn spawn_group(
    executable: &Path,
    args: &[String],
    cwd: &Path,
    environment: &[(String, String)],
    piped_stdin: bool,
) -> Result<
    (
        ChildGroupGuard,
        Option<ChildStdin>,
        ChildStdout,
        ChildStderr,
    ),
    ProbeRunError,
> {
    let mut command = Command::new(executable);
    command
        .args(args)
        .env_clear()
        .envs(environment.iter().cloned())
        .current_dir(cwd)
        .stdin(if piped_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command.spawn().map_err(|_| ProbeRunError::Start)?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or(ProbeRunError::Capture)?;
    let stderr = child.stderr.take().ok_or(ProbeRunError::Capture)?;
    let guard = ChildGroupGuard::new(child);
    if let Some(ref writer) = stdin {
        set_nonblocking(writer.as_raw_fd())?;
    }
    set_nonblocking(stdout.as_raw_fd())?;
    set_nonblocking(stderr.as_raw_fd())?;
    Ok((guard, stdin, stdout, stderr))
}

fn poll_streams(
    stdin: Option<&ChildStdin>,
    stdout: Option<&ChildStdout>,
    stderr: Option<&ChildStderr>,
    want_write: bool,
    wait: Duration,
) -> Result<(PollFlags, PollFlags, PollFlags), ProbeRunError> {
    let mut fds = Vec::with_capacity(3);
    let stdin_slot = if want_write {
        stdin.map(|fd| {
            let slot = fds.len();
            fds.push(PollFd::new(fd.as_fd(), PollFlags::POLLOUT));
            slot
        })
    } else {
        None
    };
    let stdout_slot = stdout.map(|fd| {
        let slot = fds.len();
        fds.push(PollFd::new(fd.as_fd(), PollFlags::POLLIN));
        slot
    });
    let stderr_slot = stderr.map(|fd| {
        let slot = fds.len();
        fds.push(PollFd::new(fd.as_fd(), PollFlags::POLLIN));
        slot
    });
    let timeout = PollTimeout::try_from(wait).unwrap_or(PollTimeout::ZERO);
    match poll(&mut fds, timeout) {
        Ok(_) => {}
        Err(Errno::EINTR) => {
            return Ok((PollFlags::empty(), PollFlags::empty(), PollFlags::empty()));
        }
        Err(_) => return Err(ProbeRunError::Wait),
    }
    let revents = |slot: Option<usize>| {
        slot.and_then(|index| fds[index].revents())
            .unwrap_or_else(PollFlags::empty)
    };
    Ok((
        revents(stdin_slot),
        revents(stdout_slot),
        revents(stderr_slot),
    ))
}

fn drain_reader<R: std::io::Read>(
    reader: &mut R,
    buffer: &mut StreamBuffer,
    scratch: &mut [u8; READ_CHUNK_BYTES],
) -> Result<bool, ProbeRunError> {
    loop {
        let to_read = buffer.max_read();
        match reader.read(&mut scratch[..to_read]) {
            Ok(0) => return Ok(true),
            Ok(read) => buffer.push(&scratch[..read])?,
            Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(false),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Err(ProbeRunError::Capture),
        }
    }
}

pub(super) fn run_direct(
    spec: &ProbeSpec<'_>,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<(ProbeOutput, Option<i32>), ProbeRunError> {
    if cancel.is_cancelled() {
        return Err(ProbeRunError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(ProbeRunError::TimedOut);
    }
    let stdin_data = spec.stdin.unwrap_or(&[]);
    let piped_stdin = spec.stdin.is_some();
    let (mut guard, mut stdin, stdout, stderr) = spawn_group(
        spec.executable,
        spec.args,
        spec.cwd,
        spec.environment,
        piped_stdin,
    )?;
    if stdin_data.is_empty() {
        stdin = None;
    }
    let mut stdin_offset = 0;
    let mut stdout = Some(stdout);
    let mut stderr = Some(stderr);
    let mut stdout_buf = StreamBuffer::new(spec.stream_limit);
    let mut stderr_buf = StreamBuffer::new(spec.stream_limit);
    let mut scratch = [0_u8; READ_CHUNK_BYTES];

    let read_ready =
        PollFlags::POLLIN | PollFlags::POLLHUP | PollFlags::POLLERR | PollFlags::POLLNVAL;
    let write_ready =
        PollFlags::POLLOUT | PollFlags::POLLHUP | PollFlags::POLLERR | PollFlags::POLLNVAL;

    while stdin.is_some() || stdout.is_some() || stderr.is_some() {
        if cancel.is_cancelled() {
            drop(stdin);
            drop(stdout);
            drop(stderr);
            guard.terminate_and_reap(CLEANUP_REAP_BUDGET);
            return Err(ProbeRunError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            drop(stdin);
            drop(stdout);
            drop(stderr);
            guard.terminate_and_reap(CLEANUP_REAP_BUDGET);
            return Err(ProbeRunError::TimedOut);
        }
        let wait = deadline.saturating_duration_since(now).min(POLL_SLICE);
        let (in_ev, out_ev, err_ev) =
            poll_streams(stdin.as_ref(), stdout.as_ref(), stderr.as_ref(), true, wait)?;

        if out_ev.intersects(read_ready)
            && let Some(reader) = stdout.as_mut()
            && drain_reader(reader, &mut stdout_buf, &mut scratch)?
        {
            stdout = None;
        }
        if err_ev.intersects(read_ready)
            && let Some(reader) = stderr.as_mut()
            && drain_reader(reader, &mut stderr_buf, &mut scratch)?
        {
            stderr = None;
        }
        if in_ev.intersects(write_ready)
            && let Some(writer) = stdin.as_mut()
        {
            if in_ev.intersects(PollFlags::POLLERR | PollFlags::POLLHUP | PollFlags::POLLNVAL)
                && stdin_offset < stdin_data.len()
            {
                return Err(ProbeRunError::Capture);
            }
            loop {
                match writer.write(&stdin_data[stdin_offset..]) {
                    Ok(0) => return Err(ProbeRunError::Capture),
                    Ok(written) => {
                        stdin_offset += written;
                        if stdin_offset == stdin_data.len() {
                            stdin = None;
                            break;
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(_) => return Err(ProbeRunError::Capture),
                }
            }
        }
    }

    let status = guard.wait_for_exit(deadline, cancel)?;
    let output = ProbeOutput {
        success: status.success(),
        stdout: stdout_buf.finish()?,
        stderr: stderr_buf.finish()?,
    };
    Ok((output, status.code()))
}

/// Finite newline-delimited local stdio RPC process (reserved for Codex `app-server`).
///
/// Counts cumulative stdout and stderr bytes (including notifications) and kills
/// the owned process group on drop or any error.
/// Bounded newline-delimited stdio JSON-RPC child owned in its own process group.
#[cfg(test)]
pub(in crate::agent) struct PipedRpcChild {
    guard: ChildGroupGuard,
    stdin: Option<ChildStdin>,
    stdout: Option<ChildStdout>,
    stderr: Option<ChildStderr>,
    stdout_pending: Vec<u8>,
    stderr_buf: StreamBuffer,
    total_bytes: usize,
    max_total_bytes: usize,
    valid_utf8_len: usize,
}

#[cfg(test)]
impl PipedRpcChild {
    pub(in crate::agent) fn spawn(
        executable: &Path,
        args: &[String],
        cwd: &Path,
        environment: &[(String, String)],
        max_total_bytes: usize,
        deadline: Instant,
        cancel: &CancelToken,
    ) -> Result<Self, ProbeRunError> {
        if cancel.is_cancelled() {
            return Err(ProbeRunError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(ProbeRunError::TimedOut);
        }
        let (guard, stdin, stdout, stderr) = spawn_group(executable, args, cwd, environment, true)?;
        Ok(Self {
            guard,
            stdin,
            stdout: Some(stdout),
            stderr: Some(stderr),
            stdout_pending: Vec::new(),
            stderr_buf: StreamBuffer::new(max_total_bytes),
            total_bytes: 0,
            max_total_bytes,
            valid_utf8_len: 0,
        })
    }

    pub(in crate::agent) fn write_frame(
        &mut self,
        payload: &str,
        deadline: Instant,
        cancel: &CancelToken,
    ) -> Result<(), ProbeRunError> {
        if self.stdin.is_none() {
            return Err(ProbeRunError::Capture);
        }
        if payload.contains('\n') || payload.contains('\r') || payload.contains('\0') {
            return Err(ProbeRunError::Capture);
        }
        let mut frame = Vec::with_capacity(payload.len() + 1);
        frame.extend_from_slice(payload.as_bytes());
        frame.push(b'\n');
        let mut offset = 0;
        let mut scratch = [0_u8; READ_CHUNK_BYTES];
        let read_ready =
            PollFlags::POLLIN | PollFlags::POLLHUP | PollFlags::POLLERR | PollFlags::POLLNVAL;
        let write_ready =
            PollFlags::POLLOUT | PollFlags::POLLHUP | PollFlags::POLLERR | PollFlags::POLLNVAL;
        while offset < frame.len() {
            if cancel.is_cancelled() {
                return Err(ProbeRunError::Cancelled);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(ProbeRunError::TimedOut);
            }
            let wait = deadline.saturating_duration_since(now).min(POLL_SLICE);
            let (in_ev, out_ev, err_ev) = poll_streams(
                self.stdin.as_ref(),
                self.stdout.as_ref(),
                self.stderr.as_ref(),
                true,
                wait,
            )?;
            if err_ev.intersects(read_ready) {
                self.drain_stderr(&mut scratch)?;
            }
            if out_ev.intersects(read_ready) {
                self.drain_stdout(&mut scratch)?;
            }
            if in_ev.intersects(write_ready) {
                let Some(writer) = self.stdin.as_mut() else {
                    return Err(ProbeRunError::Capture);
                };
                match writer.write(&frame[offset..]) {
                    Ok(0) => return Err(ProbeRunError::Capture),
                    Ok(written) => offset += written,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(_) => return Err(ProbeRunError::Capture),
                }
            }
        }
        Ok(())
    }

    pub(in crate::agent) fn read_frame(
        &mut self,
        deadline: Instant,
        cancel: &CancelToken,
    ) -> Result<Option<String>, ProbeRunError> {
        let mut scratch = [0_u8; READ_CHUNK_BYTES];
        let read_ready =
            PollFlags::POLLIN | PollFlags::POLLHUP | PollFlags::POLLERR | PollFlags::POLLNVAL;
        loop {
            if let Some(newline) = self.stdout_pending.iter().position(|byte| *byte == b'\n') {
                let mut line = self.stdout_pending.drain(..=newline).collect::<Vec<_>>();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                self.valid_utf8_len = 0;
                return String::from_utf8(line)
                    .map(Some)
                    .map_err(|_| ProbeRunError::Capture);
            }
            if self.stdout.is_none() {
                if !self.stdout_pending.is_empty() {
                    return Err(ProbeRunError::Capture);
                }
                return Ok(None);
            }
            if cancel.is_cancelled() {
                return Err(ProbeRunError::Cancelled);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(ProbeRunError::TimedOut);
            }
            let wait = deadline.saturating_duration_since(now).min(POLL_SLICE);
            let (_, out_ev, err_ev) = poll_streams(
                None,
                self.stdout.as_ref(),
                self.stderr.as_ref(),
                false,
                wait,
            )?;
            if err_ev.intersects(read_ready) {
                self.drain_stderr(&mut scratch)?;
            }
            if out_ev.intersects(read_ready) {
                self.drain_stdout(&mut scratch)?;
            }
        }
    }

    fn drain_stdout(&mut self, scratch: &mut [u8; READ_CHUNK_BYTES]) -> Result<(), ProbeRunError> {
        let Some(reader) = self.stdout.as_mut() else {
            return Ok(());
        };
        let remaining = self.max_total_bytes.saturating_sub(self.total_bytes);
        let to_read = remaining.saturating_add(1).min(READ_CHUNK_BYTES);
        match reader.read(&mut scratch[..to_read]) {
            Ok(0) => self.stdout = None,
            Ok(read) => {
                self.total_bytes = self.total_bytes.saturating_add(read);
                if self.total_bytes > self.max_total_bytes {
                    return Err(ProbeRunError::OutputLimitExceeded);
                }
                self.stdout_pending.extend_from_slice(&scratch[..read]);
                match std::str::from_utf8(&self.stdout_pending[self.valid_utf8_len..]) {
                    Ok(_) => self.valid_utf8_len = self.stdout_pending.len(),
                    Err(error) => {
                        self.valid_utf8_len += error.valid_up_to();
                        if error.error_len().is_some() {
                            return Err(ProbeRunError::Capture);
                        }
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Err(ProbeRunError::Capture),
        }
        Ok(())
    }

    fn drain_stderr(&mut self, scratch: &mut [u8; READ_CHUNK_BYTES]) -> Result<(), ProbeRunError> {
        let before = self.stderr_buf.bytes.len();
        let remaining = self.max_total_bytes.saturating_sub(self.total_bytes);
        self.stderr_buf.limit = before.saturating_add(remaining);
        if let Some(reader) = self.stderr.as_mut() {
            let eof = drain_reader(reader, &mut self.stderr_buf, scratch)?;
            if eof {
                self.stderr = None;
            }
        }
        let added = self.stderr_buf.bytes.len().saturating_sub(before);
        self.total_bytes = self.total_bytes.saturating_add(added);
        if self.total_bytes > self.max_total_bytes {
            return Err(ProbeRunError::OutputLimitExceeded);
        }
        Ok(())
    }
}

#[cfg(test)]
impl Drop for PipedRpcChild {
    fn drop(&mut self) {
        self.stdin = None;
        self.stdout = None;
        self.stderr = None;
        self.guard.terminate_and_reap(CLEANUP_REAP_BUDGET);
    }
}
