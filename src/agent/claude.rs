//! Claude Code translation behind the frontend-neutral agent facade.

#[cfg(not(test))]
mod instructions;
#[cfg(test)]
pub(super) mod instructions;
mod probe;

use std::path::PathBuf;

use crate::agent::{
    AgentError, AgentFrontend, AgentKind, AgentSession, CompletionStrategy, HookMetadata,
    InputSequence, LaunchRequest, LaunchSpec, SessionPlan,
    frontend::{launch_environment, shell_quote},
};

pub(crate) mod auth;
mod launch_trust;
pub(crate) mod profile;
mod session_registry;
pub(crate) mod settings;
mod transcript;
mod user_setup;

#[cfg(test)]
pub(crate) use session_registry::SessionClaim;
use session_registry::read_session_claims;
pub(crate) use session_registry::session_is_held_by_live_process;
pub(crate) use transcript::transcript_has_conversation;

pub(crate) const DEFAULT_COMMAND: &str = "claude --dangerously-skip-permissions";

pub(crate) fn compatibility_decision(
    preflight: &super::Preflight,
) -> Result<super::registry::Compatibility, AgentError> {
    probe::compatibility(preflight).map(super::registry::Compatibility::ready)
}

pub(super) const fn probe_unavailable_message() -> &'static str {
    probe::UNAVAILABLE
}

/// Claude Code command, input, completion, and transcript conventions.
pub(crate) struct ClaudeFrontend {
    command: String,
    workspace_root: PathBuf,
    projects_dir: Option<PathBuf>,
    sessions_dir: Option<PathBuf>,
    pid_alive: crate::state::PidAlive,
}

impl ClaudeFrontend {
    /// Construct a Claude adapter from its effective command and transcript roots.
    #[must_use]
    pub fn new(command: impl Into<String>, workspace_root: PathBuf, projects_dir: PathBuf) -> Self {
        let command = command.into();
        let command = command.trim_matches([' ', '\t']);
        // Claude keeps its per-process session registry next to the transcript
        // projects tree, both under `~/.claude`.
        let sessions_dir = projects_dir
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.join("sessions"));
        Self {
            command: if command.is_empty() {
                DEFAULT_COMMAND.to_owned()
            } else {
                command.to_owned()
            },
            workspace_root,
            projects_dir: Some(projects_dir),
            sessions_dir,
            pid_alive: crate::state::system_pid_alive,
        }
    }

    /// Swap the process-liveness probe so resume eligibility can be exercised
    /// without a real Claude process.
    #[cfg(test)]
    #[must_use]
    pub(super) fn with_pid_probe(mut self, pid_alive: crate::state::PidAlive) -> Self {
        self.pid_alive = pid_alive;
        self
    }

    pub(super) fn without_projects_dir(
        command: impl Into<String>,
        workspace_root: PathBuf,
    ) -> Self {
        let mut frontend = Self::new(command, workspace_root, PathBuf::new());
        frontend.projects_dir = None;
        frontend.sessions_dir = None;
        frontend
    }

    pub(super) fn command_for(command: &str, plan: &SessionPlan, prompt: Option<&str>) -> String {
        Self::command_for_with_policy(command, plan, prompt, None, None)
    }

    fn command_for_with_policy(
        command: &str,
        plan: &SessionPlan,
        prompt: Option<&str>,
        policy: Option<&str>,
        mcp_config: Option<&std::path::Path>,
    ) -> String {
        let mut parts = vec![command.trim().to_owned()];
        if let Some(path) = mcp_config {
            parts.push("--mcp-config".to_owned());
            parts.push(shell_quote(&path.display().to_string()));
            parts.push("--strict-mcp-config".to_owned());
        }
        if let Some(policy) = policy {
            parts.push("--append-system-prompt".to_owned());
            parts.push(shell_quote(policy));
        }
        match plan {
            SessionPlan::Fresh(session) => {
                parts.push("--session-id".to_owned());
                parts.push(shell_quote(session.as_str()));
            }
            SessionPlan::Resume(session) => {
                parts.push("--resume".to_owned());
                parts.push(shell_quote(session.as_str()));
            }
        }
        append_prompt(&mut parts, prompt);
        parts.join(" ")
    }

    pub(crate) fn mcp_enforcement_evidence(command: &str) -> crate::access::EnforcementEvidence {
        if is_direct_claude_invocation(command) {
            crate::access::EnforcementEvidence::strict_mcps_only()
        } else {
            crate::access::EnforcementEvidence::advisory_only()
        }
    }

    fn transcript_path(&self, session: &AgentSession) -> Option<PathBuf> {
        let project = project_dir_name(&self.workspace_root);
        Some(
            self.projects_dir
                .as_ref()?
                .join(project)
                .join(format!("{}.jsonl", session.as_str())),
        )
    }

    /// A transcript Claude can actually resume: present *and* holding at least
    /// one real turn.
    fn resumable_transcript(&self, session: &AgentSession) -> Option<PathBuf> {
        // Transcript contents never reach the log; only the rejection reason.
        let Some(path) = self.existing_transcript(session) else {
            crate::logging::log("claude resume candidate rejected reason=missing_transcript");
            return None;
        };
        let contents = match std::fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) => {
                crate::logging::log(format!(
                    "claude resume candidate rejected reason=transcript_unreadable error={error}"
                ));
                return None;
            }
        };
        if transcript_has_conversation(&contents) {
            Some(path)
        } else {
            crate::logging::log("claude resume candidate rejected reason=no_turns");
            None
        }
    }

    fn existing_transcript(&self, session: &AgentSession) -> Option<PathBuf> {
        let primary = self.transcript_path(session)?;
        if primary.is_file() {
            return Some(primary);
        }
        let file = format!("{}.jsonl", session.as_str());
        let entries = match std::fs::read_dir(self.projects_dir.as_ref()?) {
            Ok(entries) => entries,
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    crate::logging::log(format!("claude transcript search failed error={error}"));
                }
                return None;
            }
        };
        entries
            .flatten()
            .map(|entry| entry.path().join(&file))
            .find(|candidate| candidate.is_file())
    }

    /// Whether another live process still owns the session. Claude refuses
    /// `--resume` for one of those, so brain must not offer it as a candidate
    /// however complete its transcript is.
    fn session_is_held_elsewhere(&self, session: &AgentSession) -> bool {
        self.sessions_dir.as_ref().is_some_and(|directory| {
            session_is_held_by_live_process(
                &read_session_claims(directory),
                session.as_str(),
                self.pid_alive,
            )
        })
    }
}

/// Claude's project-directory name for a workspace root.
#[must_use]
pub(crate) fn project_dir_name(workspace_root: &std::path::Path) -> String {
    workspace_root.to_string_lossy().replace(['/', '.'], "-")
}

impl AgentFrontend for ClaudeFrontend {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }

    fn configured_command(&self) -> Option<&str> {
        Some(&self.command)
    }

    fn ensure_available(&self) -> Result<(), AgentError> {
        self.ensure_available_with(
            crate::agent::command_probe::Budget::default_now(),
            &crate::agent::command_probe::CancelToken::new(),
        )
    }

    fn ensure_available_with(
        &self,
        budget: crate::agent::command_probe::Budget,
        cancel: &crate::agent::command_probe::CancelToken,
    ) -> Result<(), AgentError> {
        let inferred_home = self
            .projects_dir
            .as_deref()
            .and_then(std::path::Path::parent)
            .filter(|dir| dir.file_name() == Some(std::ffi::OsStr::new(".claude")))
            .and_then(std::path::Path::parent)
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from));
        probe::ensure_compatible_with(
            &self.command,
            Some(&self.workspace_root),
            inferred_home.as_deref(),
            budget,
            cancel,
        )
    }

    fn launch_spec(&self, request: &LaunchRequest) -> Result<LaunchSpec, AgentError> {
        let mut environment = launch_environment(request, self.kind());
        let budget = request
            .preparation_budget()
            .unwrap_or_else(crate::agent::command_probe::Budget::default_now);
        let cancel = request.preparation_cancel().cloned().unwrap_or_default();
        if let Some(bundle_root) = request.launch_bundle_root() {
            launch_trust::apply_private_trust(
                &launch_trust::PrivateTrustRequest {
                    command: &self.command,
                    checked_command: request.checked_command(),
                    version_already_verified: request.compatibility().is_some(),
                    bundle_root,
                    workspace_root: request.workspace().root(),
                    home: request.workspace().paths().home(),
                    shares_skills_and_plugins: request.access_policy().mode()
                        == crate::access::AccessMode::Unrestricted,
                    budget,
                    cancel: &cancel,
                },
                &mut environment,
            )?;
        }
        let instruction_text = request.instruction_text();
        let prepared = if request.instructions().is_some() {
            let effective_cmd = if let Some(checked) = request.checked_command() {
                checked.recheck_fast(budget.effective_end(), &cancel)?;
                checked.pinned_command()
            } else {
                self.command.clone()
            };
            Some(instructions::prepare_with(
                &effective_cmd,
                request.workspace().root(),
                &environment,
                instruction_text.as_deref().expect("prepared instructions"),
                budget,
                &cancel,
            )?)
        } else {
            None
        };
        let command = prepared.as_ref().map_or_else(
            || self.command.clone(),
            |(prefix, _)| format!("{prefix} --system-prompt-snapshot off"),
        );
        let instruction_text = prepared
            .as_ref()
            .map(|(_, text)| text.as_str())
            .or(instruction_text.as_deref());
        let capability_plan = request.access_policy().capability_plan();
        if request.access_policy().mode() == crate::access::AccessMode::Unrestricted {
            crate::access::cleanup_workspace_capabilities(request.workspace())
                .map_err(|error| AgentError::Frontend(error.to_string()))?;
        } else if capability_plan.is_some() {
            crate::access::prepare_workspace_capabilities(request.workspace())
                .and_then(|()| crate::access::cleanup_codex_runtime_artifacts(request.workspace()))
                .map_err(|error| AgentError::Frontend(error.to_string()))?;
        }
        if let Some(plan) = capability_plan.filter(|plan| !plan.skills.uses_global_configuration())
        {
            request.render_capabilities(plan)?;
        }
        let mcp_config = capability_plan
            .filter(|plan| !plan.mcps.uses_global_configuration())
            .map(|plan| {
                let path = request.workspace().paths().capability_mcp_config();
                crate::access::write_claude_runtime_config(request.workspace(), plan)
                    .map_err(|error| AgentError::Frontend(error.to_string()))?;
                Ok::<_, AgentError>(path)
            })
            .transpose()?;
        let report = capability_plan.map_or_else(Default::default, |plan| {
            let evidence = if mcp_config.is_some() {
                Self::mcp_enforcement_evidence(&self.command)
            } else {
                crate::access::EnforcementEvidence::advisory_only()
            };
            plan.enforcement_report(evidence)
        });
        Ok(LaunchSpec::new(
            Self::command_for_with_policy(
                &command,
                request.session_plan(),
                request.initial_prompt(),
                instruction_text,
                mcp_config.as_deref(),
            ),
            request.workspace().root().to_path_buf(),
            environment,
            HookMetadata::none(),
        )
        .with_capabilities(report))
    }

    fn rollback_launch(&self, _request: &LaunchRequest) -> Result<(), AgentError> {
        Ok(())
    }

    fn input_for(
        &self,
        action: crate::agent::AgentAction<'_>,
    ) -> Result<InputSequence, AgentError> {
        Ok(match action {
            crate::agent::AgentAction::TypeText(text) => InputSequence::text(text),
            crate::agent::AgentAction::SubmitNow => InputSequence::bytes(b"\r"),
            crate::agent::AgentAction::FollowUpAfterActiveTurn(text) => {
                InputSequence::text_then_key(text, b"\r")
            }
            crate::agent::AgentAction::StartNewSession => InputSequence::bytes(b"/new\r"),
        })
    }

    fn completion_strategy(&self) -> Result<CompletionStrategy, AgentError> {
        Ok(CompletionStrategy::Hook)
    }

    fn resume_candidate_exists(&self, session: &AgentSession) -> Result<bool, AgentError> {
        if self.resumable_transcript(session).is_none() {
            return Ok(false);
        }
        if self.session_is_held_elsewhere(session) {
            crate::logging::log("claude resume candidate rejected reason=live_pid_lock");
            return Ok(false);
        }
        Ok(true)
    }

    fn response_id(&self, session: &AgentSession) -> Result<String, AgentError> {
        Ok(session.as_str().to_owned())
    }

    fn can_resume_response_session(&self, _session: &AgentSession) -> Result<bool, AgentError> {
        Ok(true)
    }
}

/// Flags Brain appends to a Claude launch. A configured command that already
/// carries one of them is a wrapper Brain cannot reason about.
const CLAUDE_OWNED_FLAGS: [&str; 7] = [
    "--",
    "--mcp-config",
    "--strict-mcp-config",
    "--append-system-prompt",
    "--session-id",
    "--resume",
    "--bare",
];

fn is_direct_claude_invocation(command: &str) -> bool {
    crate::agent::direct_command::is_direct_invocation(command, "claude", &CLAUDE_OWNED_FLAGS)
}

fn append_prompt(parts: &mut Vec<String>, prompt: Option<&str>) {
    if let Some(prompt) = prompt {
        let prompt = prompt.trim();
        if !prompt.is_empty() {
            parts.push("--".to_owned());
            parts.push(shell_quote(prompt));
        }
    }
}
