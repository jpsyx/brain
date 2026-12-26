//! Validated preflight context separating safe isolated probes from effective launch settings.

use std::{
    ffi::OsStr,
    fmt::{Debug, Formatter},
    path::{Path, PathBuf},
    time::Instant,
};

use crate::{
    agent::{
        AgentError, AgentKind,
        command_probe::{
            Budget, CancelToken, ProbeOutput, ProbeRunError, ProbeStage, ShellProbeRunner,
            create_private_probe_dir, isolated_environment, sanitized_path_env, set_env,
        },
        direct_command::{LiteralCommand, ResolveError, parse_launch, resolve_executable},
    },
    workspace::WorkspaceId,
};

pub(crate) mod binding;
mod cache;
mod context;
pub(crate) mod files;
mod layers;

#[cfg(test)]
mod codex_workspace_tests;
#[cfg(test)]
mod tests;

pub(super) use cache::{
    CacheEntry, CapabilityCache, CapabilityKey, FileIdentity, IdentityError,
    hash_open_file_identity,
};
use context::{ambient_selector_env, preflight_error};
pub(super) use context::{
    is_safe_absolute_dir, map_cache_error, prepare_context_probe_with, unavailable_error,
};
pub(super) use files::read_regular_file_bounded;
pub(super) use layers::Admission;
use layers::{InspectInput, LayerInventory, ManagedPaths, inspect_layers};

/// Positive executable build facts attached after compatibility probing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuildFacts {
    pub(crate) version: Option<String>,
}

/// Failure returned while constructing a `Preflight` context before spawning any subprocess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreflightError {
    NotFound,
    Rejected(AgentError),
}

/// Validated, pre-execution context shared across compatibility probes and launch checks.
pub(crate) struct Preflight {
    kind: AgentKind,
    raw_command: String,
    path_env: String,
    command: LiteralCommand,
    resolved_executable: PathBuf,
    executable_identity: FileIdentity,
    forwarder_chain: Vec<(PathBuf, FileIdentity)>,
    workspace_root: Option<PathBuf>,
    workspace_id: Option<WorkspaceId>,
    home: Option<PathBuf>,
    budget: Budget,
    cancel: CancelToken,
    layers: LayerInventory,
    build_facts: Option<BuildFacts>,
}

impl Debug for Preflight {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Preflight")
            .field("kind", &self.kind)
            .field("command", &self.command)
            .field("identity", &self.executable_identity)
            .field("forwarders_n", &self.forwarder_chain.len())
            .field("has_workspace_root", &self.workspace_root.is_some())
            .field("has_workspace_id", &self.workspace_id.is_some())
            .field("has_home", &self.home.is_some())
            .field("layers", &self.layers)
            .field("build_facts", &self.build_facts)
            .finish_non_exhaustive()
    }
}

/// Inputs for `Preflight::prepare`.
pub(in crate::agent::preflight) struct PreflightInput<'a> {
    pub(in crate::agent::preflight) kind: AgentKind,
    pub(in crate::agent::preflight) raw_command: &'a str,
    pub(in crate::agent::preflight) workspace_root: Option<&'a Path>,
    pub(in crate::agent::preflight) workspace_id: Option<WorkspaceId>,
    pub(in crate::agent::preflight) home: Option<&'a Path>,
    pub(in crate::agent::preflight) managed: &'a ManagedPaths,
    pub(in crate::agent::preflight) env: &'a [(String, String)],
    pub(in crate::agent::preflight) path_env: Option<&'a OsStr>,
    pub(in crate::agent::preflight) budget: Budget,
    pub(in crate::agent::preflight) cancel: CancelToken,
}

impl Preflight {
    /// Parse, resolve, hash, and statically validate a configured command before running it.
    pub(in crate::agent::preflight) fn prepare(
        input: &PreflightInput<'_>,
    ) -> Result<Self, PreflightError> {
        let deadline = input.budget.effective_end();
        if input.cancel.is_cancelled() {
            return Err(PreflightError::Rejected(preflight_error(
                input.kind,
                "preflight was cancelled",
            )));
        }
        if Instant::now() >= deadline {
            return Err(PreflightError::Rejected(preflight_error(
                input.kind,
                "preflight budget expired",
            )));
        }
        let parsed =
            parse_launch(input.kind, input.raw_command).map_err(PreflightError::Rejected)?;
        let resolved =
            resolve_executable(input.kind, &parsed, input.path_env, deadline, &input.cancel)
                .map_err(|error| match error {
                    ResolveError::NotFound => PreflightError::NotFound,
                    ResolveError::Rejected(err) => PreflightError::Rejected(err),
                })?;
        let executable_identity = resolved.executable_identity;
        let forwarder_chain = resolved.forwarder_chain;
        let layers = inspect_layers(&InspectInput {
            kind: input.kind,
            command: &resolved.command,
            workspace_root: input.workspace_root,
            home: input.home,
            managed: input.managed,
            env: input.env,
            deadline,
            cancel: &input.cancel,
        });
        if layers.admission() == Admission::Refuse {
            return Err(PreflightError::Rejected(preflight_error(
                input.kind,
                layers.first_denial_reason(),
            )));
        }
        let workspace_root = input
            .workspace_root
            .map(|root| std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()));
        let path_env = input.path_env.map_or_else(sanitized_path_env, |value| {
            value.to_string_lossy().into_owned()
        });
        Ok(Self {
            kind: input.kind,
            raw_command: input.raw_command.to_owned(),
            path_env,
            command: resolved.command,
            resolved_executable: resolved.resolved_executable,
            executable_identity,
            forwarder_chain,
            workspace_root,
            workspace_id: input.workspace_id,
            home: input.home.map(Path::to_path_buf),
            budget: input.budget,
            cancel: input.cancel.clone(),
            layers,
            build_facts: None,
        })
    }

    /// Convenience builder using system managed paths and ambient selector env variables.
    pub(crate) fn for_command(
        kind: AgentKind,
        raw_command: &str,
        workspace_root: Option<&Path>,
        workspace_id: Option<WorkspaceId>,
        home: Option<&Path>,
        budget: Budget,
        cancel: CancelToken,
    ) -> Result<Self, PreflightError> {
        let managed = ManagedPaths::system();
        let env = ambient_selector_env(kind);
        let path_value = std::ffi::OsString::from(sanitized_path_env());
        Self::prepare(&PreflightInput {
            kind,
            raw_command,
            workspace_root,
            workspace_id,
            home,
            managed: &managed,
            env: &env,
            path_env: Some(path_value.as_os_str()),
            budget,
            cancel,
        })
    }

    #[must_use]
    pub(super) const fn command(&self) -> &LiteralCommand {
        &self.command
    }

    #[must_use]
    pub(super) fn resolved_executable(&self) -> &Path {
        &self.resolved_executable
    }

    #[must_use]
    pub(super) fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    #[cfg(test)]
    #[must_use]
    pub(super) fn with_little_time(mut self) -> Self {
        self.budget = Budget::for_duration(Instant::now(), std::time::Duration::from_millis(200))
            .expect("a short budget");
        self
    }

    #[must_use]
    pub(super) const fn budget(&self) -> Budget {
        self.budget
    }

    #[must_use]
    pub(super) const fn cancel(&self) -> &CancelToken {
        &self.cancel
    }

    #[must_use]
    pub(super) const fn admission(&self) -> Admission {
        self.layers.admission()
    }

    #[cfg(test)]
    #[must_use]
    const fn layers(&self) -> &LayerInventory {
        &self.layers
    }

    #[cfg(test)]
    #[must_use]
    pub(super) fn with_build_facts(mut self, facts: BuildFacts) -> Self {
        self.build_facts = Some(facts);
        self
    }

    /// Build the exact capability-cache key for this resolved executable and command.
    #[must_use]
    pub(super) fn capability_key(&self, expected_version: Option<String>) -> CapabilityKey {
        let mut assignments = self.command.assignments.clone();
        assignments.sort();
        CapabilityKey {
            kind: self.kind.as_str(),
            assignments,
            executable: self.resolved_executable.clone(),
            args: self.command.args.clone(),
            identity: self.executable_identity.clone(),
            forwarder_chain: self.forwarder_chain.clone(),
            expected_version: expected_version
                .or_else(|| self.build_facts.as_ref().and_then(|f| f.version.clone())),
        }
    }

    /// Raw configured command string captured during preflight.
    #[must_use]
    pub(crate) fn raw_command(&self) -> &str {
        &self.raw_command
    }

    /// Capture an immutable checked-command binding for pre-spawn revalidation.
    #[must_use]
    pub(crate) fn checked_command(&self) -> binding::CheckedCommand {
        binding::CheckedCommand::new(binding::CheckedCommandInput {
            kind: self.kind,
            raw_command: self.raw_command.clone(),
            path_env: self.path_env.clone(),
            resolved_executable: self.resolved_executable.clone(),
            executable_identity: self.executable_identity.clone(),
            forwarder_chain: self.forwarder_chain.clone(),
            pinned_assignments: self.command.assignments.clone(),
            pinned_args: self.command.args.clone(),
        })
    }

    /// Normalized configured arguments safe to pass to an isolated probe.
    pub(super) fn isolated_probe_args(&self) -> Result<Vec<String>, AgentError> {
        self.command.isolated_probe_args(self.kind)
    }

    /// Run one isolated stage against a specific verified native binary path
    /// (such as a Codex Node platform vendor binary) under this preflight's
    /// budget and cancellation token.
    pub(super) fn run_isolated_binary_stage(
        &self,
        binary: &Path,
        stage: ProbeStage,
        extra_args: &[&str],
    ) -> Result<ProbeOutput, ProbeRunError> {
        let directory = create_private_probe_dir("brain-agent-probe")?;
        let environment = isolated_environment(&directory);
        let argv: Vec<String> = extra_args.iter().map(|arg| (*arg).to_owned()).collect();
        let result = ShellProbeRunner::for_stage(stage)
            .with_budget(self.budget, self.cancel.clone())
            .run_direct(binary, &argv, &directory, &environment, None);
        let _ = std::fs::remove_dir_all(directory);
        result
    }

    /// Return the resolved Codex native vendor binary if this preflight
    /// traversed a Node `@openai/codex` package.
    #[must_use]
    pub(super) fn codex_vendor_binary(&self) -> Option<&Path> {
        self.forwarder_chain.iter().rev().find_map(|(path, _)| {
            let s = path.to_string_lossy();
            (s.contains("/vendor/") && path.file_name().and_then(|n| n.to_str()) == Some("codex"))
                .then_some(path.as_path())
        })
    }

    /// Execute one bounded probe stage in a fresh `0o700` empty `cwd` and `HOME`/`XDG`.
    pub(super) fn run_isolated_stage(
        &self,
        stage: ProbeStage,
        extra_args: &[&str],
    ) -> Result<ProbeOutput, ProbeRunError> {
        self.run_isolated_stage_with_env(stage, extra_args, &[])
    }

    /// Execute one bounded probe stage in a fresh `0o700` empty `cwd` and `HOME`/`XDG`,
    /// layering extra stage-specific environment variables after configured assignments.
    pub(super) fn run_isolated_stage_with_env(
        &self,
        stage: ProbeStage,
        extra_args: &[&str],
        extra_env: &[(&str, &str)],
    ) -> Result<ProbeOutput, ProbeRunError> {
        let safe_args = self
            .isolated_probe_args()
            .map_err(|_| ProbeRunError::Start)?;
        let directory = create_private_probe_dir("brain-agent-probe")?;
        let mut environment = isolated_environment(&directory);
        for (name, value) in &self.command.assignments {
            set_env(&mut environment, name.clone(), value.clone());
        }
        for &(name, value) in extra_env {
            set_env(&mut environment, name.to_owned(), value.to_owned());
        }
        let mut argv = safe_args;
        argv.extend(extra_args.iter().map(|arg| (*arg).to_owned()));
        let result = ShellProbeRunner::for_stage(stage)
            .with_budget(self.budget, self.cancel.clone())
            .run_direct(
                &self.resolved_executable,
                &argv,
                &directory,
                &environment,
                None,
            );
        let _ = std::fs::remove_dir_all(directory);
        result
    }
}
