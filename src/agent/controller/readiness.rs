//! Launch-local initialization readiness tracking (90 s bound) and closed,
//! content-free failure classification.

use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nix::fcntl::{OFlag, open, openat};
use nix::sys::stat::{Mode, fstat};
use nix::unistd::close;

use crate::agent::AgentKind;

/// Maximum time a newly spawned frontend child has to signal verified
/// initialization before Brain classifies it as a startup timeout.
pub(crate) const READINESS_TIMEOUT: Duration = Duration::from_secs(90);

const MAX_READY_BYTES: usize = 32;

/// Observed initialization state of one spawned controller child.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadinessState {
    Pending,
    Ready,
    TimedOut,
    ExitedBeforeReady,
}

/// Closed, content-free launch failure categories surfaced to doctor, TUI
/// banners, and logs without echoing user prompts, tokens, or raw paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchFailureCategory {
    MissingAuth,
    PolicyRefused,
    ChangedBytes,
    DependencyStartup,
    UnsupportedVersion,
    AbsentEvent,
}

impl LaunchFailureCategory {
    #[must_use]
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::MissingAuth => "missing-auth",
            Self::PolicyRefused => "policy-refused",
            Self::ChangedBytes => "changed-bytes",
            Self::DependencyStartup => "dependency-startup",
            Self::UnsupportedVersion => "unsupported-version",
            Self::AbsentEvent => "absent-event",
        }
    }

    #[must_use]
    pub(crate) const fn remedy(self) -> &'static str {
        match self {
            Self::MissingAuth => "Sign in to the selected frontend or configure provider credentials.",
            Self::PolicyRefused => "Review workspace/user frontend configuration and remove conflicting or untrusted entries.",
            Self::ChangedBytes => "Run `brain tasks doctor -w <workspace>` or reinstall managed hooks so workspace scripts match Brain's expected bytes.",
            Self::DependencyStartup => "Check local runtime/plugin startup and retry; inspect `brain logs` for the phase code.",
            Self::UnsupportedVersion => "Install a supported frontend build or update the configured command in `brain env`.",
            Self::AbsentEvent => "Verify managed lifecycle hooks are enabled and retry the launch.",
        }
    }
}

/// Closed stage enum returned by a failing launch or preparation stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchFailureStage {
    Auth,
    Policy,
    Integrity,
    DependencyStartup,
    Compatibility,
    ReadinessTimeout,
    AuthorityLost,
}

/// Map a typed failing stage to its closed, content-free failure category
/// without substring-matching error display text.
#[must_use]
pub(crate) const fn classify_stage_failure(stage: LaunchFailureStage) -> LaunchFailureCategory {
    match stage {
        LaunchFailureStage::Auth => LaunchFailureCategory::MissingAuth,
        LaunchFailureStage::Policy | LaunchFailureStage::AuthorityLost => {
            LaunchFailureCategory::PolicyRefused
        }
        LaunchFailureStage::Integrity => LaunchFailureCategory::ChangedBytes,
        LaunchFailureStage::DependencyStartup => LaunchFailureCategory::DependencyStartup,
        LaunchFailureStage::Compatibility => LaunchFailureCategory::UnsupportedVersion,
        LaunchFailureStage::ReadinessTimeout => LaunchFailureCategory::AbsentEvent,
    }
}

/// Whether a newly spawned interactive launch publishes `lifecycle/ready`
/// during startup without waiting for a first user turn.
///
/// - Claude and pi publish `lifecycle/ready` during startup.
/// - Resumed OpenCode publishes `lifecycle/ready` at plugin load via
///   `BRAIN_OPENCODE_RESUME_ID`.
/// - Codex (`codex-cli 0.178.0`) and cold fresh OpenCode (`1.19.5`) publish
///   `lifecycle/ready` only once their first turn begins.
#[must_use]
pub(crate) const fn launch_ready_before_first_turn(kind: AgentKind, resumed: bool) -> bool {
    match kind {
        AgentKind::Claude | AgentKind::Pi => true,
        AgentKind::OpenCode => resumed,
        AgentKind::Codex => false,
    }
}

/// Pure helper checking whether an uninitialized child has exceeded 90 s.
#[must_use]
pub(crate) fn is_readiness_expired(started: Instant, now: Instant, ready: bool) -> bool {
    !ready && now.saturating_duration_since(started) >= READINESS_TIMEOUT
}

/// Tracks one launch's private `lifecycle/ready` marker with strict owner,
/// mode, type, and exact frontend-tag validation.
pub(crate) struct ReadinessTracker {
    started: Option<Instant>,
    expected_kind: AgentKind,
    lifecycle_dir: PathBuf,
    ready: bool,
}

impl ReadinessTracker {
    #[must_use]
    pub(crate) const fn new(
        started: Instant,
        expected_kind: AgentKind,
        lifecycle_dir: PathBuf,
    ) -> Self {
        Self {
            started: Some(started),
            expected_kind,
            lifecycle_dir,
            ready: false,
        }
    }

    /// Track `lifecycle/ready` without starting the 90 s timeout until a turn
    /// actually begins (used for promptless launches on first-turn-ready
    /// frontends such as Codex and cold fresh OpenCode).
    #[must_use]
    pub(crate) const fn new_deferred(expected_kind: AgentKind, lifecycle_dir: PathBuf) -> Self {
        Self {
            started: None,
            expected_kind,
            lifecycle_dir,
            ready: false,
        }
    }

    /// Start the 90 s readiness timeout clock once if it was deferred.
    pub(crate) fn arm_timeout(&mut self, now: Instant) {
        self.started.get_or_insert(now);
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) const fn is_ready(&self) -> bool {
        self.ready
    }

    /// Poll readiness once without blocking. Once `Ready`, an idle manual turn
    /// never expires regardless of elapsed time.
    pub(crate) fn poll(&mut self, now: Instant, child_alive: bool) -> ReadinessState {
        if self.ready {
            return ReadinessState::Ready;
        }
        if verify_ready_marker(&self.lifecycle_dir, self.expected_kind) {
            self.ready = true;
            return ReadinessState::Ready;
        }
        if !child_alive {
            return ReadinessState::ExitedBeforeReady;
        }
        if self
            .started
            .is_some_and(|started| is_readiness_expired(started, now, false))
        {
            return ReadinessState::TimedOut;
        }
        ReadinessState::Pending
    }
}

fn verify_ready_marker(lifecycle_dir: &Path, expected_kind: AgentKind) -> bool {
    let dir_flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
    let Ok(dir_fd) = open(lifecycle_dir, dir_flags, Mode::empty()) else {
        return false;
    };
    let result = (|| {
        let dir_stat = fstat(dir_fd).ok()?;
        let uid = std::fs::metadata(lifecycle_dir).ok()?.uid();
        if dir_stat.st_uid != uid || (dir_stat.st_mode & 0o077) != 0 {
            return None;
        }
        let file_flags =
            OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
        let file_fd = openat(Some(dir_fd), Path::new("ready"), file_flags, Mode::empty()).ok()?;
        let file_result = (|| {
            let st = fstat(file_fd).ok()?;
            let is_regular = (st.st_mode & nix::libc::S_IFMT) == nix::libc::S_IFREG;
            if !is_regular
                || st.st_nlink != 1
                || st.st_uid != dir_stat.st_uid
                || (st.st_mode & 0o077) != 0
                || st.st_size < 0
                || usize::try_from(st.st_size).ok()? > MAX_READY_BYTES
            {
                return None;
            }
            let file = unsafe_free_read_fd(file_fd)?;
            let expected = format!("{}\n", expected_kind.as_str());
            (file == expected.as_bytes()).then_some(())
        })();
        let _ = close(file_fd);
        file_result
    })();
    let _ = close(dir_fd);
    result.is_some()
}

fn unsafe_free_read_fd(fd: std::os::fd::RawFd) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; MAX_READY_BYTES + 1];
    loop {
        match nix::unistd::read(fd, &mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len().saturating_add(n) > MAX_READY_BYTES {
                    return None;
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(nix::errno::Errno::EINTR) => {}
            Err(_) => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests;
