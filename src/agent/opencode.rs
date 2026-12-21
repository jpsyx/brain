//! OpenCode translation behind the frontend-neutral agent facade.

mod config;
#[cfg(not(test))]
mod instructions;
#[cfg(test)]
pub(super) mod instructions;
pub(crate) mod plugin;
mod probe;
#[cfg(not(test))]
mod session;
#[cfg(test)]
pub(super) mod session;

#[cfg(test)]
pub(crate) use probe::seed_fixture_compatibility;

#[cfg(test)]
mod instructions_tests;

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use crate::agent::{
    AgentError, AgentFrontend, AgentKind, AgentSession, CompletionStrategy, HookMetadata,
    InputSequence, LaunchRequest, LaunchSpec, SessionPlan,
    frontend::{launch_environment, shell_quote},
};

pub(crate) const DEFAULT_COMMAND: &str = "opencode";

pub(crate) fn compatibility_decision(
    preflight: &super::Preflight,
) -> Result<super::registry::Compatibility, AgentError> {
    instructions::validate_prefix(preflight.raw_command())?;
    if preflight.admission() == crate::agent::preflight::Admission::Isolate {
        return Err(AgentError::Frontend(
            "OpenCode preflight refused: untrusted project configuration or plugins require explicit plugin isolation before launch."
                .to_owned(),
        ));
    }
    let report = probe::compatibility(preflight)?;
    let prompted_resume = if report.version() == Some("1.19.5") && report.supports_mini() {
        Ok(())
    } else {
        Err(AgentError::Frontend(
            "use OpenCode 1.19.5 with `--mini` support for prompted resume".to_owned(),
        ))
    };
    Ok(super::registry::Compatibility::with_prompted_resume(
        report.version().map(str::to_owned),
        prompted_resume,
    ))
}

pub(super) const fn probe_unavailable_message() -> &'static str {
    probe::UNAVAILABLE
}

/// OpenCode command, input, completion, and session conventions.
pub(crate) struct OpenCodeFrontend {
    command: String,
    workspace_root: PathBuf,
    inherited_config: Option<String>,
    session_snapshot: Mutex<Option<Result<session::SessionSnapshot, AgentError>>>,
    compatibility_report: Mutex<Option<probe::CompatibilityReport>>,
}

impl OpenCodeFrontend {
    /// Construct an OpenCode adapter from its effective launch command.
    #[must_use]
    #[cfg(test)]
    pub(crate) fn new(command: impl Into<String>) -> Self {
        Self::for_workspace(
            command,
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        )
    }

    /// Construct an OpenCode adapter scoped to one resolved workspace root.
    #[must_use]
    pub(crate) fn for_workspace(
        command: impl Into<String>,
        workspace_root: impl Into<PathBuf>,
    ) -> Self {
        let command = command.into();
        let command = command.trim_matches([' ', '\t']);
        Self {
            command: if command.is_empty() {
                DEFAULT_COMMAND.to_owned()
            } else {
                command.to_owned()
            },
            workspace_root: workspace_root.into(),
            inherited_config: std::env::var("OPENCODE_CONFIG_CONTENT").ok(),
            session_snapshot: Mutex::new(None),
            compatibility_report: Mutex::new(None),
        }
    }

    fn discover_once_with(
        &self,
        command: &str,
        budget: crate::agent::command_probe::Budget,
        cancel: &crate::agent::command_probe::CancelToken,
    ) -> Result<session::SessionSnapshot, AgentError> {
        let mut snapshot = self.session_snapshot.lock().map_err(|_| {
            AgentError::Frontend("OpenCode session discovery cache is unavailable".to_owned())
        })?;
        snapshot
            .get_or_insert_with(|| {
                session::discover_with(command, &self.workspace_root, budget, cancel)
            })
            .clone()
    }

    fn clear_discovery(&self) {
        if let Ok(mut snapshot) = self.session_snapshot.lock() {
            *snapshot = None;
        }
    }

    pub(super) fn command_for(command: &str, plan: &SessionPlan, prompt: Option<&str>) -> String {
        Self::command_for_with_mode(command, plan, prompt, false)
    }

    fn command_for_with_mode(
        command: &str,
        plan: &SessionPlan,
        prompt: Option<&str>,
        use_mini: bool,
    ) -> String {
        let mut parts = vec![command.trim().to_owned()];
        if use_mini && !command.split_whitespace().any(|token| token == "--mini") {
            parts.push("--mini".to_owned());
        }
        parts.push("--agent".to_owned());
        parts.push("brain".to_owned());
        if let SessionPlan::Resume(session) = plan {
            parts.push("--session".to_owned());
            parts.push(shell_quote(session.as_str()));
        }
        if let Some(prompt) = prompt.map(str::trim).filter(|prompt| !prompt.is_empty()) {
            parts.push("--prompt".to_owned());
            parts.push(shell_quote(prompt));
        }
        parts.join(" ")
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_test_compatibility(self, version: &str, supports_mini: bool) -> Self {
        if let Ok(mut cached) = self.compatibility_report.lock() {
            *cached = Some(probe::CompatibilityReport::for_test(version, supports_mini));
        }
        self
    }

    fn should_use_mini(
        version: Option<&str>,
        supports_mini: bool,
        plan: &SessionPlan,
        prompt: Option<&str>,
    ) -> Result<bool, AgentError> {
        if !matches!(plan, SessionPlan::Resume(_))
            || prompt.is_none_or(|text| text.trim().is_empty())
        {
            return Ok(false);
        }
        if version == Some("1.19.5") && supports_mini {
            Ok(true)
        } else {
            Err(AgentError::Frontend(
                "use OpenCode 1.19.5 with `--mini` support for prompted resume".to_owned(),
            ))
        }
    }
}

impl AgentFrontend for OpenCodeFrontend {
    fn kind(&self) -> AgentKind {
        AgentKind::OpenCode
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
        instructions::validate_prefix(&self.command)?;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let report = probe::compatibility_with(
            &self.command,
            Some(&self.workspace_root),
            home.as_deref(),
            budget,
            cancel,
        )?;
        let mut cached = self
            .compatibility_report
            .lock()
            .map_err(|_| AgentError::Frontend("OpenCode compatibility cache lock poisoned".to_owned()))?;
        *cached = Some(report);
        drop(cached);
        Ok(())
    }

    fn launch_spec(&self, request: &LaunchRequest) -> Result<LaunchSpec, AgentError> {
        self.clear_discovery();
        let mut inherited = config::parse(self.inherited_config.as_deref())?;
        let mut environment = launch_environment(request, self.kind());
        environment.retain(|(name, _)| name != "OPENCODE_CONFIG_CONTENT");
        if let Some(config) = &self.inherited_config {
            environment.push(("OPENCODE_CONFIG_CONTENT".to_owned(), config.clone()));
        }
        let budget = request
            .preparation_budget()
            .unwrap_or_else(crate::agent::command_probe::Budget::default_now);
        let cancel = request.preparation_cancel().cloned().unwrap_or_default();
        if request.instructions().is_some() {
            let effective_cmd = if let Some(checked) = request.checked_command() {
                checked.recheck_fast(budget.effective_end(), &cancel)?;
                checked.pinned_command()
            } else {
                self.command.clone()
            };
            let prior = instructions::resolve_with(
                &effective_cmd,
                request.workspace().root(),
                &environment,
                budget,
                &cancel,
            )?;
            config::set_effective_prompt(&mut inherited, prior)?;
        }
        let instruction_text = request.instruction_text();
        let brain_prompt = instruction_text.as_deref().unwrap_or(
            "You are the Brain agent. Follow the user's request and report completion clearly.",
        );
        let capability_plan = request.access_policy().capability_plan();
        let mcp_launch = capability_plan
            .filter(|plan| !plan.mcps.uses_global_configuration())
            .map(crate::access::opencode_mcp_launch);
        let selected_skill_names = capability_plan
            .filter(|plan| !plan.skills.uses_global_configuration())
            .map(|plan| plan.skills.available_names());
        let selected_directory = capability_plan
            .filter(|plan| !plan.skills.uses_global_configuration())
            .map(|plan| {
                request
                    .render_capabilities(plan)
                    .map(|report| report.rendered_dir)
            })
            .transpose()?;
        let selected_skills = selected_directory
            .as_ref()
            .zip(selected_skill_names.as_ref());
        let plugin_path = request.launch_lifecycle_dir().map_or_else(
            || {
                request
                    .workspace()
                    .root()
                    .join(".brain/hooks/opencode_brain_plugin.js")
            },
            |dir| dir.join("opencode_brain_plugin.js"),
        );
        if let Err(error) = plugin::merge_explicit_plugin(&mut inherited, &plugin_path) {
            let category = crate::agent::classify_stage_failure(
                crate::agent::LaunchFailureStage::DependencyStartup,
            );
            crate::logging::log(format!(
                "opencode plugin merge failed category={}",
                category.code()
            ));
            return Err(error);
        }
        let config = config::merge(
            inherited,
            brain_prompt,
            mcp_launch.as_ref().map(|launch| launch.entries.clone()),
            selected_skills
                .as_ref()
                .map(|(path, names)| (path.as_path(), names.as_slice())),
        )?;
        if request.access_policy().mode() == crate::access::AccessMode::Unrestricted {
            crate::access::cleanup_workspace_capabilities(request.workspace())
                .map_err(|error| AgentError::Frontend(error.to_string()))?;
        } else if capability_plan.is_some() {
            crate::access::prepare_workspace_capabilities(request.workspace())
                .and_then(|()| crate::access::cleanup_claude_runtime_artifacts(request.workspace()))
                .and_then(|()| crate::access::cleanup_codex_runtime_artifacts(request.workspace()))
                .map_err(|error| AgentError::Frontend(error.to_string()))?;
        }
        if let Some(plan) = capability_plan.filter(|plan| !plan.skills.uses_global_configuration())
        {
            request.render_capabilities(plan)?;
        }
        environment.retain(|(name, _)| name != "OPENCODE_CONFIG_CONTENT");
        if let Some(launch) = mcp_launch.as_ref() {
            environment.extend(launch.environment.iter().cloned());
        }
        environment.push(("OPENCODE_CONFIG_CONTENT".to_owned(), config));
        let capabilities = capability_plan.map_or_else(Default::default, |plan| {
            plan.enforcement_report(crate::access::EnforcementEvidence::advisory_only())
        });
        let use_mini = if let Some(compat) = request.compatibility() {
            let is_prompted_resume = matches!(request.session_plan(), SessionPlan::Resume(_))
                && request
                    .initial_prompt()
                    .is_some_and(|text| !text.trim().is_empty());
            if is_prompted_resume {
                compat.prompted_resume().map_err(Clone::clone)?;
                true
            } else {
                false
            }
        } else {
            let cached_report = self
                .compatibility_report
                .lock()
                .map_err(|_| {
                    AgentError::Frontend("OpenCode compatibility cache lock poisoned".to_owned())
                })?
                .clone();
            match cached_report {
                Some(report) => Self::should_use_mini(
                    report.version(),
                    report.supports_mini(),
                    request.session_plan(),
                    request.initial_prompt(),
                )?,
                None => Self::should_use_mini(
                    None,
                    false,
                    request.session_plan(),
                    request.initial_prompt(),
                )?,
            }
        };
        Ok(LaunchSpec::new(
            Self::command_for_with_mode(
                &self.command,
                request.session_plan(),
                request.initial_prompt(),
                use_mini,
            ),
            request.workspace().root().to_path_buf(),
            environment,
            HookMetadata::none(),
        )
        .with_capabilities(capabilities))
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
            crate::agent::AgentAction::StartNewSession => InputSequence::bytes_then_key(b"/new", b"\r"),
        })
    }

    fn completion_strategy(&self) -> Result<CompletionStrategy, AgentError> {
        Ok(CompletionStrategy::Hook)
    }

    fn resume_candidate_exists(&self, session: &AgentSession) -> Result<bool, AgentError> {
        self.resume_candidate_exists_with(
            session,
            crate::agent::command_probe::Budget::default_now(),
            &crate::agent::command_probe::CancelToken::new(),
        )
    }

    fn resume_candidate_exists_with(
        &self,
        session: &AgentSession,
        budget: crate::agent::command_probe::Budget,
        cancel: &crate::agent::command_probe::CancelToken,
    ) -> Result<bool, AgentError> {
        self.resume_candidate_exists_pinned_with(session, None, budget, cancel)
    }

    fn resume_candidate_exists_pinned_with(
        &self,
        session: &AgentSession,
        pinned_command: Option<&str>,
        budget: crate::agent::command_probe::Budget,
        cancel: &crate::agent::command_probe::CancelToken,
    ) -> Result<bool, AgentError> {
        let command = pinned_command.unwrap_or(&self.command);
        let exists = self
            .discover_once_with(command, budget, cancel)
            .map(|snapshot| snapshot.contains(session))?;
        if !exists {
            crate::logging::log(
                "opencode resume candidate rejected reason=not_in_workspace_sessions",
            );
        }
        Ok(exists)
    }

    fn response_id(&self, session: &AgentSession) -> Result<String, AgentError> {
        let identity = format!("brain://opencode/response/{}", session.as_str());
        Ok(uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, identity.as_bytes()).to_string())
    }

    fn can_resume_response_session(&self, session: &AgentSession) -> Result<bool, AgentError> {
        self.can_resume_response_session_pinned(session, None)
    }

    fn can_resume_response_session_pinned(
        &self,
        session: &AgentSession,
        pinned_command: Option<&str>,
    ) -> Result<bool, AgentError> {
        let command = pinned_command.unwrap_or(&self.command);
        let exists = session::discover(command, Path::new(&self.workspace_root))
            .map(|snapshot| snapshot.contains(session))?;
        if !exists {
            crate::logging::log(
                "opencode response resume rejected reason=not_in_workspace_sessions",
            );
        }
        Ok(exists)
    }
}
