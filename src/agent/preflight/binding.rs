//! Immutable checked-command snapshot bound across discovery, trust, and spawn.

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::PermissionsExt as _,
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

/// Verified executable identity and forwarding chain captured during preflight.
///
/// Bound into `LaunchSpec` (sanitized `PATH`, merged prefix/forwarder env
/// assignments, and pinned canonical executable + forwarder args) and
/// fast-rechecked immediately before trust/instructions/spawn and post-spawn
/// without blocking the UI thread with full-file SHA-256 hashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckedCommand {
    raw_command: String,
    entry_executable_token: String,
    entry_canonical: PathBuf,
    pinned_executable: PathBuf,
    pinned_assignments: Vec<(String, String)>,
    pinned_args: Vec<String>,
    path_env: String,
    expected_files: Vec<(PathBuf, FileIdentity)>,
}

/// Inputs collected from a validated `Preflight` to build a `CheckedCommand`.
pub(super) struct CheckedCommandInput {
    pub(super) kind: AgentKind,
    pub(super) raw_command: String,
    pub(super) path_env: String,
    pub(super) resolved_executable: PathBuf,
    pub(super) executable_identity: FileIdentity,
    pub(super) forwarder_chain: Vec<(PathBuf, FileIdentity)>,
    pub(super) pinned_assignments: Vec<(String, String)>,
    pub(super) pinned_args: Vec<String>,
}

impl CheckedCommand {
    pub(super) fn new(input: CheckedCommandInput) -> Self {
        let entry_executable_token = parse_launch(input.kind, &input.raw_command)
            .map(|parsed| parsed.executable.display().to_string())
            .unwrap_or_default();
        let pinned_executable =
            fs::canonicalize(&input.resolved_executable).unwrap_or(input.resolved_executable);
        // If `forwarder_chain` begins with a shell wrapper (different from the
        // expanded `pinned_executable`), the initial entry lookup on `PATH`
        // resolves to that wrapper's canonical path; otherwise it resolves
        // directly to `pinned_executable`.
        let entry_canonical = resolve_fast_target(&entry_executable_token, &input.path_env)
            .unwrap_or_else(|_| pinned_executable.clone());

        let mut expected_files = Vec::with_capacity(1 + input.forwarder_chain.len());
        expected_files.push((pinned_executable.clone(), input.executable_identity));
        expected_files.extend(input.forwarder_chain);

        Self {
            raw_command: input.raw_command,
            entry_executable_token,
            entry_canonical,
            pinned_executable,
            pinned_assignments: input.pinned_assignments,
            pinned_args: input.pinned_args,
            path_env: input.path_env,
            expected_files,
        }
    }

    /// Canonical path of the verified target executable.
    #[must_use]
    pub(crate) fn pinned_executable(&self) -> &Path {
        &self.pinned_executable
    }

    /// Expanded forwarder and configured arguments captured during preflight.
    #[must_use]
    pub(crate) fn pinned_args(&self) -> &[String] {
        &self.pinned_args
    }

    /// Pinned allowlisted env assignments + canonical executable + expanded args
    /// rendered as a shell command string for checked instruction/discovery
    /// subprocesses.
    #[must_use]
    pub(crate) fn pinned_command(&self) -> String {
        let mut parts =
            Vec::with_capacity(self.pinned_assignments.len() + 1 + self.pinned_args.len());
        for (name, value) in &self.pinned_assignments {
            parts.push(format!("{name}={}", shell_quote(value)));
        }
        parts.push(shell_quote(&self.pinned_executable.display().to_string()));
        for arg in &self.pinned_args {
            parts.push(shell_quote(arg));
        }
        parts.join(" ")
    }

    /// Bind `spec` to the verified canonical executable, expanded forwarder
    /// arguments, merged prefix assignments, and sanitized `PATH` so `/bin/sh`
    /// never re-resolves a bare command name against ambient or relative `PATH`
    /// entries (such as `.`) and never drops prefix env or forwarder flags.
    pub(crate) fn bind_launch_spec(&self, spec: &mut LaunchSpec) {
        set_env(&mut spec.environment, "PATH".to_owned(), self.path_env.clone());
        for (name, value) in &self.pinned_assignments {
            set_env(&mut spec.environment, name.clone(), value.clone());
        }
        let mut pinned_parts = Vec::with_capacity(1 + self.pinned_args.len());
        pinned_parts.push(shell_quote(&self.pinned_executable.display().to_string()));
        for arg in &self.pinned_args {
            pinned_parts.push(shell_quote(arg));
        }
        let pinned_prefix = pinned_parts.join(" ");
        let raw_trimmed = self.raw_command.trim();
        let spec_trimmed = spec.command.trim_start();
        if !raw_trimmed.is_empty()
            && let Some(rest) = spec_trimmed.strip_prefix(raw_trimmed)
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            spec.command = format!("{pinned_prefix}{rest}");
        }
    }

    /// Fast synchronous pre/post-spawn recheck comparing current `PATH`
    /// resolution (requiring executable bits), canonical entry target, and
    /// `stat` metadata directly against every already-hashed `FileIdentity`
    /// across the executable and entire forwarder/Node/vendor chain.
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
        let current_entry = resolve_fast_target(&self.entry_executable_token, &current_path)?;
        if current_entry != self.entry_canonical {
            return Err(AgentError::Frontend(
                "configured agent executable changed before spawn; retry to verify the current binary"
                    .to_owned(),
            ));
        }
        for (path, expected) in &self.expected_files {
            let meta = fs::metadata(path).map_err(|_| {
                AgentError::Frontend(
                    "configured agent executable disappeared or changed before spawn; retry to verify the current binary"
                        .to_owned(),
                )
            })?;
            if !expected.matches_metadata(&meta) {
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
        let meta = fs::metadata(candidate).map_err(|_| {
            AgentError::Frontend(
                "configured agent executable disappeared or changed before spawn; retry to verify the current binary"
                    .to_owned(),
            )
        })?;
        if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
            return Err(AgentError::Frontend(
                "configured agent executable disappeared or changed before spawn; retry to verify the current binary"
                    .to_owned(),
            ));
        }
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
        if let Ok(meta) = fs::metadata(&probe)
            && meta.is_file()
            && meta.permissions().mode() & 0o111 != 0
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
