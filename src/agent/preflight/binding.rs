//! Immutable checked-command snapshot bound across discovery, trust, and spawn.

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    time::Instant,
};

use crate::agent::{
    AgentError, AgentKind, LaunchSpec,
    command_probe::{CancelToken, sanitized_path_env, set_env},
    direct_command::parse_launch,
    frontend::shell_quote,
    preflight::FileIdentity,
};

/// Fast OS-level metadata identity checked at the synchronous spawn barrier
/// without streaming large binaries on the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StatIdentity {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: i64,
    mtime_nsec: i64,
    ctime: i64,
    ctime_nsec: i64,
    mode: u32,
}

impl StatIdentity {
    fn from_path(path: &Path) -> Result<Self, AgentError> {
        let meta = fs::metadata(path).map_err(|_| {
            AgentError::Frontend(
                "configured agent executable disappeared or changed before spawn; retry to verify the current binary"
                    .to_owned(),
            )
        })?;
        Ok(Self {
            dev: meta.dev(),
            ino: meta.ino(),
            len: meta.len(),
            mtime: meta.mtime(),
            mtime_nsec: meta.mtime_nsec(),
            ctime: meta.ctime(),
            ctime_nsec: meta.ctime_nsec(),
            mode: meta.mode(),
        })
    }
}

/// Verified executable identity and forwarding chain captured during preflight.
///
/// Bound into `LaunchSpec` (sanitized `PATH` and pinned absolute executable)
/// and fast-rechecked immediately before and after `AgentTransport::spawn`
/// without blocking the UI thread with full-file SHA-256 hashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckedCommand {
    kind: AgentKind,
    raw_command: String,
    raw_executable_token: String,
    path_env: String,
    resolved_executable: PathBuf,
    canonical_executable: PathBuf,
    executable_identity: FileIdentity,
    forwarder_chain: Vec<(PathBuf, FileIdentity)>,
    stat_snapshots: Vec<(PathBuf, StatIdentity)>,
}

impl CheckedCommand {
    pub(super) fn new(
        kind: AgentKind,
        raw_command: String,
        path_env: String,
        resolved_executable: PathBuf,
        executable_identity: FileIdentity,
        forwarder_chain: Vec<(PathBuf, FileIdentity)>,
    ) -> Self {
        let raw_executable_token = parse_launch(kind, &raw_command)
            .map(|parsed| parsed.executable.display().to_string())
            .unwrap_or_default();
        let canonical_executable =
            fs::canonicalize(&resolved_executable).unwrap_or_else(|_| resolved_executable.clone());
        let mut stat_snapshots = Vec::with_capacity(1 + forwarder_chain.len());
        if let Ok(stat) = StatIdentity::from_path(&canonical_executable) {
            stat_snapshots.push((canonical_executable.clone(), stat));
        }
        for (path, _) in &forwarder_chain {
            if let Ok(stat) = StatIdentity::from_path(path) {
                stat_snapshots.push((path.clone(), stat));
            }
        }
        Self {
            kind,
            raw_command,
            raw_executable_token,
            path_env,
            resolved_executable,
            canonical_executable,
            executable_identity,
            forwarder_chain,
            stat_snapshots,
        }
    }

    /// Bind `spec` to the verified absolute executable and sanitized `PATH` so
    /// `/bin/sh` never re-resolves a bare command name against ambient or
    /// relative `PATH` entries (such as `.`).
    pub(crate) fn bind_launch_spec(&self, spec: &mut LaunchSpec) {
        set_env(&mut spec.environment, "PATH".to_owned(), self.path_env.clone());
        if self.raw_executable_token.is_empty() {
            return;
        }
        let pinned = shell_quote(&self.canonical_executable.display().to_string());
        let trimmed = spec.command.trim_start();
        if let Some(rest) = trimmed.strip_prefix(&self.raw_executable_token)
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            spec.command = format!("{pinned}{rest}");
        } else {
            let quoted_raw = shell_quote(&self.raw_executable_token);
            if let Some(rest) = trimmed.strip_prefix(&quoted_raw)
                && (rest.is_empty() || rest.starts_with(char::is_whitespace))
            {
                spec.command = format!("{pinned}{rest}");
            }
        }
    }

    /// Fast synchronous pre/post-spawn recheck comparing current `PATH`
    /// resolution, canonical symlink target, and `stat` identities across the
    /// resolved executable and entire forwarder/vendor chain.
    pub(crate) fn recheck_fast(
        &self,
        deadline: Instant,
        cancel: &CancelToken,
    ) -> Result<(), AgentError> {
        if cancel.is_cancelled() {
            return Err(AgentError::Frontend(
                "agent launch preparation was cancelled".to_owned(),
            ));
        }
        if Instant::now() >= deadline {
            return Err(AgentError::Frontend(
                "agent launch preparation exceeded its deadline".to_owned(),
            ));
        }
        let current_path = sanitized_path_env();
        let current_resolved = resolve_fast_target(&self.raw_executable_token, &current_path)?;
        if current_resolved != self.canonical_executable {
            return Err(AgentError::Frontend(
                "configured agent executable changed before spawn; retry to verify the current binary"
                    .to_owned(),
            ));
        }
        for (path, expected_stat) in &self.stat_snapshots {
            let actual = StatIdentity::from_path(path)?;
            if actual != *expected_stat {
                return Err(AgentError::Frontend(
                    "configured agent executable changed before spawn; retry to verify the current binary"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }
}

fn resolve_fast_target(executable_token: &str, path_env: &str) -> Result<PathBuf, AgentError> {
    let candidate = Path::new(executable_token);
    if candidate.components().count() > 1 || candidate.is_absolute() {
        return fs::canonicalize(candidate).map_err(|_| {
            AgentError::Frontend(
                "configured agent executable disappeared or changed before spawn; retry to verify the current binary"
                    .to_owned(),
            )
        });
    }
    for dir in std::env::split_paths(OsStr::new(path_env)) {
        if dir.as_os_str().is_empty() || !dir.is_absolute() {
            continue;
        }
        let probe = dir.join(executable_token);
        if probe.is_file()
            && let Ok(canon) = fs::canonicalize(&probe)
        {
            return Ok(canon);
        }
    }
    Err(AgentError::Frontend(
        "configured agent executable disappeared or changed before spawn; retry to verify the current binary"
            .to_owned(),
    ))
}
