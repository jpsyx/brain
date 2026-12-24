//! Registry of functional agent frontends and their integration contracts.

mod compatibility;
mod contract;
pub(crate) mod events;

pub(crate) use compatibility::{Compatibility, LaunchMode};

use contract::{
    CLAUDE_HEALTH, CLAUDE_LIFECYCLE, CODEX_HEALTH, CODEX_LIFECYCLE, OPENCODE_HEALTH,
    OPENCODE_LIFECYCLE, PI_HEALTH, PI_LIFECYCLE,
};
pub(crate) use contract::{
    HealthCheckDescriptor, HealthCheckExpectation, HookCommandStyle, LifecycleInstallation,
    LifecyclePayload, SHARED_BRIDGE_LIFECYCLE,
};
pub(crate) use events::{
    HookLayout, ManagedEvent, find_valid_managed_hook_command,
    has_exact_managed_hook_for_install, render_hook_command, repair_managed_commands,
};

use std::path::Path;

use crate::{
    access::EnforcementEvidence,
    agent::{
        AgentFrontend, AgentKind, ClaudeFrontend, CodexFrontend, OpenCodeFrontend, PiFrontend,
        Preflight, SessionPlan,
        command_probe::{Budget, CancelToken},
        direct_command::{
            CLAUDE_GRAMMAR, CODEX_GRAMMAR, CommandGrammar, OPENCODE_GRAMMAR, PI_GRAMMAR,
        },
        preflight::{PreflightError, unavailable_error},
    },
    workspace::{CommandContext, WorkspaceContext},
};

type FrontendConstructor = fn(&WorkspaceContext, String) -> Box<dyn AgentFrontend>;
type CommandBuilder = fn(&str, &SessionPlan, Option<&str>) -> String;
type CapabilityEvidence = fn(&str) -> EnforcementEvidence;
type CompatibilityProbe = fn(&Preflight) -> Result<Compatibility, crate::agent::AgentError>;

/// Complete construction and integration contract for one functional frontend.
pub(crate) struct FrontendRegistration {
    kind: AgentKind,
    label: &'static str,
    command_key: &'static str,
    default_command: &'static str,
    constructor: FrontendConstructor,
    command_builder: CommandBuilder,
    lifecycle: &'static [LifecycleInstallation],
    health_checks: &'static [HealthCheckDescriptor],
    capability_evidence: CapabilityEvidence,
    compatibility_probe: Option<CompatibilityProbe>,
    command_grammar: &'static CommandGrammar,
}

impl FrontendRegistration {
    #[must_use]
    pub(crate) const fn kind(&self) -> AgentKind {
        self.kind
    }

    #[must_use]
    pub(crate) const fn label(&self) -> &'static str {
        self.label
    }

    #[must_use]
    pub(crate) const fn command_key(&self) -> &'static str {
        self.command_key
    }

    #[must_use]
    pub(crate) const fn command_grammar(&self) -> &'static CommandGrammar {
        self.command_grammar
    }

    #[must_use]
    pub(crate) const fn default_command(&self) -> &'static str {
        self.default_command
    }

    #[must_use]
    pub(crate) fn configured_command(&self, command: &CommandContext) -> String {
        crate::env::resolve_one(command, self.command_key)
            .unwrap_or_else(|| self.default_command.to_owned())
    }

    #[must_use]
    pub(crate) fn frontend(&self, command: &CommandContext) -> Box<dyn AgentFrontend> {
        (self.constructor)(&command.workspace, self.configured_command(command))
    }

    #[must_use]
    pub(crate) const fn lifecycle(&self) -> &'static [LifecycleInstallation] {
        self.lifecycle
    }

    #[must_use]
    pub(crate) const fn health_checks(&self) -> &'static [HealthCheckDescriptor] {
        self.health_checks
    }

    #[must_use]
    pub(crate) const fn capability_evidence(&self) -> CapabilityEvidence {
        self.capability_evidence
    }

    pub(crate) fn decide(
        &self,
        preflight: &Preflight,
        mode: LaunchMode,
    ) -> Result<Compatibility, crate::agent::AgentError> {
        let Some(probe) = self.compatibility_probe else {
            return Ok(Compatibility::ready(None));
        };
        probe(preflight)?.enforce(mode)
    }

    pub(crate) fn check_compatibility_decision(
        &self,
        command: &str,
        workspace: Option<&WorkspaceContext>,
        home: Option<&Path>,
        mode: LaunchMode,
    ) -> Option<Result<Compatibility, crate::agent::AgentError>> {
        self.compatibility_probe?;
        let preflight = match Preflight::for_command(
            self.kind,
            command,
            workspace.map(WorkspaceContext::root),
            workspace.map(WorkspaceContext::id),
            home,
            Budget::default_now(),
            CancelToken::new(),
        ) {
            Ok(preflight) => preflight,
            Err(PreflightError::NotFound) => return Some(Err(unavailable_error(self.kind))),
            Err(PreflightError::Rejected(error)) => return Some(Err(error)),
        };
        Some(self.decide(&preflight, mode))
    }

    #[cfg(test)]
    pub(crate) fn check_compatibility(
        &self,
        command: &str,
        workspace: Option<&WorkspaceContext>,
        home: Option<&Path>,
    ) -> Option<Result<Option<String>, crate::agent::AgentError>> {
        self.check_compatibility_decision(command, workspace, home, LaunchMode::Interactive)
            .map(|result| result.map(|compat| compat.version().map(str::to_owned)))
    }

    #[must_use]
    pub(crate) const fn requires_compatibility_probe(&self) -> bool {
        self.compatibility_probe.is_some()
    }

    #[must_use]
    pub(crate) const fn frontend_constructor(&self) -> FrontendConstructor {
        self.constructor
    }

    #[must_use]
    pub(crate) fn build_command(
        &self,
        configured_command: &str,
        plan: &SessionPlan,
        prompt: Option<&str>,
    ) -> String {
        (self.command_builder)(configured_command, plan, prompt)
    }
}

fn claude_frontend(workspace: &WorkspaceContext, configured: String) -> Box<dyn AgentFrontend> {
    let workspace_root = workspace.root().to_path_buf();
    match std::env::var_os("HOME") {
        Some(home) => Box::new(ClaudeFrontend::new(
            configured,
            workspace_root,
            std::path::PathBuf::from(home)
                .join(".claude")
                .join("projects"),
        )),
        None => Box::new(ClaudeFrontend::without_projects_dir(
            configured,
            workspace_root,
        )),
    }
}

fn codex_frontend(_workspace: &WorkspaceContext, configured: String) -> Box<dyn AgentFrontend> {
    Box::new(CodexFrontend::new(configured))
}

fn opencode_frontend(workspace: &WorkspaceContext, configured: String) -> Box<dyn AgentFrontend> {
    Box::new(OpenCodeFrontend::for_workspace(
        configured,
        workspace.root(),
    ))
}

fn pi_frontend(workspace: &WorkspaceContext, configured: String) -> Box<dyn AgentFrontend> {
    Box::new(PiFrontend::for_workspace(configured, workspace.root()))
}

const fn advisory_evidence(_command: &str) -> EnforcementEvidence {
    EnforcementEvidence::advisory_only()
}

static REGISTRATIONS: [FrontendRegistration; 4] = [
    FrontendRegistration {
        kind: AgentKind::Claude,
        label: "Claude",
        command_key: "claude_cmd",
        default_command: super::DEFAULT_CLAUDE_COMMAND,
        constructor: claude_frontend,
        command_builder: ClaudeFrontend::command_for,
        lifecycle: &CLAUDE_LIFECYCLE,
        health_checks: &CLAUDE_HEALTH,
        capability_evidence: ClaudeFrontend::mcp_enforcement_evidence,
        compatibility_probe: Some(super::claude_compatibility_decision),
        command_grammar: &CLAUDE_GRAMMAR,
    },
    FrontendRegistration {
        kind: AgentKind::Codex,
        label: "Codex",
        command_key: "codex_cmd",
        default_command: super::DEFAULT_CODEX_COMMAND,
        constructor: codex_frontend,
        command_builder: CodexFrontend::command_for,
        lifecycle: &CODEX_LIFECYCLE,
        health_checks: &CODEX_HEALTH,
        capability_evidence: advisory_evidence,
        compatibility_probe: Some(super::codex_compatibility_decision),
        command_grammar: &CODEX_GRAMMAR,
    },
    FrontendRegistration {
        kind: AgentKind::OpenCode,
        label: "OpenCode",
        command_key: "opencode_cmd",
        default_command: super::DEFAULT_OPENCODE_COMMAND,
        constructor: opencode_frontend,
        command_builder: OpenCodeFrontend::command_for,
        lifecycle: &OPENCODE_LIFECYCLE,
        health_checks: &OPENCODE_HEALTH,
        capability_evidence: advisory_evidence,
        compatibility_probe: Some(super::opencode_compatibility_decision),
        command_grammar: &OPENCODE_GRAMMAR,
    },
    FrontendRegistration {
        kind: AgentKind::Pi,
        label: "pi",
        command_key: "pi_cmd",
        default_command: super::DEFAULT_PI_COMMAND,
        constructor: pi_frontend,
        command_builder: PiFrontend::command_for,
        lifecycle: &PI_LIFECYCLE,
        health_checks: &PI_HEALTH,
        capability_evidence: PiFrontend::capability_evidence,
        compatibility_probe: Some(super::pi_compatibility_decision),
        command_grammar: &PI_GRAMMAR,
    },
];

/// Every frontend registration in stable display order.
#[must_use]
pub(crate) const fn registrations() -> &'static [FrontendRegistration; 4] {
    &REGISTRATIONS
}

/// Registration for one selected frontend.
#[must_use]
pub(crate) fn registration(kind: AgentKind) -> &'static FrontendRegistration {
    REGISTRATIONS
        .iter()
        .find(|registration| registration.kind == kind)
        .expect("AgentKind::ALL and the frontend registry stay exhaustive")
}

pub(crate) fn primary_session_health_check() -> Option<HealthCheckDescriptor> {
    REGISTRATIONS
        .iter()
        .flat_map(FrontendRegistration::health_checks)
        .copied()
        .find(|descriptor| {
            matches!(
                descriptor.expectation(),
                HealthCheckExpectation::ManagedEvent {
                    event: ManagedEvent::SessionStart,
                    ..
                }
            )
        })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn registry_covers_every_frontend_with_complete_integration_metadata() {
        let registrations = registrations();
        assert_eq!(registrations.len(), AgentKind::ALL.len());
        assert_eq!(
            registrations
                .iter()
                .map(FrontendRegistration::kind)
                .collect::<Vec<_>>(),
            AgentKind::ALL
        );

        for registration in registrations {
            assert_ne!(registration.label().len(), 0);
            assert_ne!(registration.command_key().len(), 0);
            assert_ne!(registration.default_command().len(), 0);
            assert_ne!(registration.lifecycle().len(), 0);
            assert_ne!(registration.health_checks().len(), 0);
            assert_eq!(
                registration.command_grammar().executable,
                registration.kind().as_str()
            );
            let _ = registration.capability_evidence()(registration.default_command());
            let _ = registration.frontend_constructor();
        }
    }

    #[test]
    fn lifecycle_installation_ids_are_globally_unique() {
        let installations = registrations()
            .iter()
            .flat_map(FrontendRegistration::lifecycle)
            .collect::<Vec<_>>();
        let ids = installations
            .iter()
            .map(|installation| installation.id())
            .collect::<BTreeSet<_>>();

        assert_eq!(ids.len(), installations.len());
    }

    #[test]
    fn registry_probes_compatibility_for_all_four_frontends() {
        assert!(
            registration(AgentKind::Claude).requires_compatibility_probe(),
            "Claude receiver hooks require the prompt_id compatibility floor"
        );
        assert!(
            registration(AgentKind::Codex).requires_compatibility_probe(),
            "Codex requires exact codex-cli 0.178.0 compatibility probing"
        );
        assert!(
            registration(AgentKind::OpenCode).requires_compatibility_probe(),
            "OpenCode retains its existing capability probe"
        );
        assert!(
            registration(AgentKind::Pi).requires_compatibility_probe(),
            "pi retains its compatibility probe"
        );
    }

    fn fake_claude_command(version_output: &str) -> (tempfile::TempDir, String) {
        let temporary = tempfile::tempdir().expect("temporary Claude command");
        let version_file = temporary.path().join("version.txt");
        std::fs::write(&version_file, format!("{version_output}\n"))
            .expect("write fake Claude version");
        let cfg = format!("VERSION_FILE={}\n", version_file.display());
        let binary = crate::agent::compiled_fixture::install_fixture(
            temporary.path(),
            "fake claude",
            &cfg,
        );
        let command = format!(
            "{} --model brain",
            crate::agent::frontend::shell_quote(&binary.display().to_string())
        );
        (temporary, command)
    }

    fn claude_compatibility(command: &str) -> Result<Option<String>, crate::agent::AgentError> {
        registration(AgentKind::Claude)
            .check_compatibility(command, None, None)
            .expect("Claude registry compatibility probe")
    }

    #[test]
    fn claude_compatibility_rejects_the_version_before_prompt_id_support() {
        let (_temporary, command) = fake_claude_command("2.1.195 (Claude Code)");

        let error = claude_compatibility(&command).expect_err("Claude below version floor");
        let message = error.to_string();

        assert_eq!(
            message,
            "frontend error: Claude is incompatible: version 2.1.195 does not provide the required `prompt_id` hook field. Update Claude Code to 2.1.196 or later, or set `brain env set claude_cmd <command>` to a compatible command."
        );
        assert!(!message.contains("fake claude"));
    }

    #[test]
    fn claude_compatibility_accepts_the_exact_supported_private_profile_build() {
        let (_temporary, command) = fake_claude_command("2.1.345 (Claude Code)");

        assert_eq!(
            claude_compatibility(&command),
            Ok(Some("2.1.345".to_owned()))
        );
    }

    #[test]
    fn claude_compatibility_rejects_malformed_version_output() {
        let (_temporary, command) = fake_claude_command("Claude Code current");

        assert_eq!(
            claude_compatibility(&command)
                .expect_err("malformed Claude version")
                .to_string(),
            "frontend error: Claude is incompatible: the configured command returned an unrecognized version. Update Claude Code to 2.1.196 or later, or set `brain env set claude_cmd <command>` to a compatible command."
        );
    }

    #[test]
    fn claude_compatibility_rejects_numeric_output_without_claude_identity() {
        let (_temporary, command) = fake_claude_command("Python 3.9.6");

        assert_eq!(
            claude_compatibility(&command)
                .expect_err("numeric output from a non-Claude command")
                .to_string(),
            "frontend error: Claude is incompatible: the configured command returned an unrecognized version. Update Claude Code to 2.1.196 or later, or set `brain env set claude_cmd <command>` to a compatible command."
        );
    }

    #[test]
    fn claude_compatibility_rejects_noisy_or_ambiguous_wrapper_output() {
        let (_temporary, command) = fake_claude_command("wrapper 9.9.9\n2.1.195 (Claude Code)");

        assert_eq!(
            claude_compatibility(&command)
                .expect_err("wrapper output with multiple numeric versions")
                .to_string(),
            "frontend error: Claude is incompatible: the configured command returned an unrecognized version. Update Claude Code to 2.1.196 or later, or set `brain env set claude_cmd <command>` to a compatible command."
        );
    }

    #[test]
    fn claude_compatibility_rejects_an_unavailable_command() {
        assert_eq!(
            claude_compatibility("brain-missing-claude-command-9bde08bd")
                .expect_err("unavailable Claude command")
                .to_string(),
            "frontend error: Claude is unavailable: the configured command could not run. Install Claude Code 2.1.196 or later, or set `brain env set claude_cmd <command>` to a compatible command."
        );
    }

    #[test]
    fn d42_claude_private_readiness_rejects_uncharacterized_builds() {
        let (_tmp_floor, cmd_floor) = fake_claude_command("2.1.196 (Claude Code)");
        let err_floor = claude_compatibility(&cmd_floor)
            .expect_err("2.1.196 must fail effective private-profile readiness");
        assert!(
            err_floor.to_string().contains("2.1.345"),
            "expected 2.1.345 requirement, got: {err_floor}"
        );

        let (_tmp_newer, cmd_newer) = fake_claude_command("3.4.5 (Claude Code)");
        let err_newer = claude_compatibility(&cmd_newer)
            .expect_err("3.4.5 must fail effective private-profile readiness");
        assert!(
            err_newer.to_string().contains("2.1.345"),
            "expected 2.1.345 requirement, got: {err_newer}"
        );

        let (_tmp_ok, cmd_ok) = fake_claude_command("2.1.345 (Claude Code)");
        assert_eq!(
            claude_compatibility(&cmd_ok),
            Ok(Some("2.1.345".to_owned()))
        );
    }

    #[test]
    fn d42_opencode_compatibility_distinguishes_interactive_from_prompted_resume() {
        let compat = Compatibility::with_prompted_resume(
            Some("1.19.5".to_owned()),
            Err(crate::agent::AgentError::Frontend(
                "use OpenCode 1.19.5 with `--mini` support for prompted resume".to_owned(),
            )),
        );
        assert!(compat.prompted_resume().is_err());
        assert!(compat.detail().contains("interactive ok"));
        assert!(compat.clone().enforce(LaunchMode::Interactive).is_ok());
        assert!(compat.enforce(LaunchMode::PromptedResume).is_err());
    }
}
