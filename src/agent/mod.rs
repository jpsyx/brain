//! Frontend-neutral control of interactive coding agents.
//!
//! The facade accepts semantic operations such as typing, submitting, and
//! queueing work. Frontends translate those operations into their own launch,
//! input, hook, and transcript conventions; transports own the PTY details.

mod claude;
mod codex;
mod command_probe;
#[cfg(test)]
pub(crate) mod compiled_fixture;
mod controller;
pub mod default_frontend;
mod direct_command;
pub(crate) mod frontend;
pub mod hooks;
mod input;
mod instructions;
mod observation;
mod pi;
mod preflight;
mod registry;
pub mod retired;
pub mod session;

use std::{
    error::Error,
    fmt::{Display, Formatter},
};

pub use crate::access::AccessPolicy;
pub(crate) use controller::refusal::Refusal;
pub(crate) use controller::watch::WatchedLaunch;
pub use controller::{AgentController, AgentTransport, ChildExitObservation};
pub use default_frontend::resolved_frontend;
pub use frontend::{LaunchRequest, LaunchSpec};
pub use hooks::HookMetadata;
pub use input::{InputSequence, InputWrite};
pub use instructions::LaunchInstructions;
pub use observation::{
    AgentObservationBoundary, AgentObservationCursor, AgentObservationError, AgentObservationPhase,
    AgentObservationRequest, AgentObservationResult, AgentProgressPulse,
};
pub use session::{
    AgentKind, AgentSession, CompletionStatus, CompletionStrategy, SessionPlan, SessionScope,
    SessionStore,
};

pub(crate) use claude::ClaudeFrontend;
pub(crate) use claude::DEFAULT_COMMAND as DEFAULT_CLAUDE_COMMAND;
pub(crate) use claude::compatibility_decision as claude_compatibility_decision;
pub(crate) use claude::project_dir_name as claude_project_dir_name;
pub(crate) use codex::CodexFrontend;
pub(crate) use codex::DEFAULT_COMMAND as DEFAULT_CODEX_COMMAND;
pub(crate) use codex::compatibility_decision as codex_compatibility_decision;
#[cfg(test)]
pub(crate) use codex::override_sessions_dir_for_test as override_codex_sessions_dir_for_test;
pub(crate) use command_probe::{Budget, CancelToken};
pub(crate) use controller::issued::{IssuedBinding, IssuedSpawn};
pub(crate) use controller::pending::PendingLaunch;
pub(crate) use controller::preparation::PreparedLaunch;
pub(crate) use controller::readiness::{
    LaunchFailureStage, ReadinessState, ReadinessTracker, classify_stage_failure,
    launch_ready_before_first_turn,
};
pub(crate) use direct_command::parse_launch;
pub(crate) use frontend::{AgentAction, AgentFrontend};
pub(crate) use pi::DEFAULT_COMMAND as DEFAULT_PI_COMMAND;
pub(crate) use pi::PiFrontend;
pub(crate) use pi::compatibility_decision as pi_compatibility_decision;
#[cfg(test)]
pub(crate) use pi::sessions::{
    override_sessions_dir_for_test as override_pi_sessions_dir_for_test,
    session_file_name as pi_session_file_name,
};
pub(crate) use preflight::Preflight;
pub(crate) use preflight::files::verify_static_file_contents;
pub(crate) use registry::{
    HealthCheckDescriptor, HealthCheckExpectation, HookCommandStyle, HookLayout,
    LifecycleInstallation, LifecyclePayload, ManagedEvent, SHARED_BRIDGE_LIFECYCLE,
    find_valid_managed_hook_command, has_exact_managed_hook_for_install,
    primary_session_health_check, registration, registrations, render_hook_command,
    repair_managed_commands,
};

pub(crate) fn configured_command(
    command: &crate::workspace::CommandContext,
    kind: AgentKind,
) -> String {
    registration(kind).configured_command(command)
}

pub(crate) fn configured_frontend_with_command(
    workspace: &crate::workspace::WorkspaceContext,
    kind: AgentKind,
    configured_command: String,
) -> Box<dyn AgentFrontend> {
    (registration(kind).frontend_constructor())(workspace, configured_command)
}

pub(crate) fn configured_frontend(
    command: &crate::workspace::CommandContext,
    kind: AgentKind,
) -> Box<dyn AgentFrontend> {
    registration(kind).frontend(command)
}

pub(crate) fn build_command(
    kind: AgentKind,
    configured_command: &str,
    plan: &SessionPlan,
    prompt: Option<&str>,
) -> String {
    registration(kind).build_command(configured_command, plan, prompt)
}

/// A facade, frontend, or transport operation could not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentError {
    /// A controller operation needs non-blank semantic text.
    EmptyInput,
    /// A frontend session identifier was blank.
    EmptySessionId,
    /// A launch request did not match its controller's immutable context.
    ContextMismatch,
    /// Workspace sync temporarily owns the package needed before launch.
    WorkspaceSyncBusy,
    /// An unfinished incoming sync must be recovered before launching.
    WorkspaceSyncInterrupted(String),
    /// Another TUI or tab has this conversation open.
    ConversationOpen { workspace: String, title: String },
    /// An agent of an ended TUI may still be running this conversation.
    ConversationProtected { address: String, restart: bool },
    /// The ownership record could not be used.
    OwnershipUnavailable(String),
    /// A frontend rejected an otherwise valid facade request.
    Frontend(String),
    /// An installed frontend did not answer a launch check in time.
    NoAnswer(AgentKind),
    /// A transport could not start or communicate with its child process.
    Transport(String),
    /// A selected frontend is known but intentionally unavailable.
    UnsupportedFrontend(AgentKind),
}

impl AgentError {
    /// Ownership messages contain private titles or full release addresses.
    pub(crate) fn log_detail(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::ConversationOpen { .. } => "conversation-open".into(),
            Self::ConversationProtected { .. } => "conversation-protected".into(),
            Self::OwnershipUnavailable(_) => "ownership-unavailable".into(),
            _ => self.to_string().into(),
        }
    }
}

impl Display for AgentError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyInput => formatter.write_str("agent input cannot be blank"),
            Self::EmptySessionId => formatter.write_str("agent session id cannot be blank"),
            Self::ContextMismatch => {
                formatter.write_str("launch request does not match controller context")
            }
            Self::WorkspaceSyncBusy => {
                formatter.write_str("workspace sync is in progress; retry after it completes")
            }
            Self::WorkspaceSyncInterrupted(detail) => formatter.write_str(detail),
            Self::ConversationOpen { workspace, title } => write!(
                formatter,
                "This conversation is already open in {workspace}, tab {title}."
            ),
            Self::ConversationProtected { restart: true, .. } => formatter.write_str(
                "The TUI that had this conversation ended while starting it. Restart this computer to open it again.",
            ),
            Self::ConversationProtected { address, .. } => write!(
                formatter,
                "An earlier agent may still be running this conversation. Check it with: brain server release {address}"
            ),
            Self::OwnershipUnavailable(message) => formatter.write_str(message),
            Self::Frontend(message) => write!(formatter, "frontend error: {message}"),
            Self::NoAnswer(kind) => write!(
                formatter,
                "{} is installed but did not answer in time. This computer may be busy: try again, and if it keeps happening, check the command set as `{}`.",
                registration(*kind).label(),
                registration(*kind).command_key()
            ),
            Self::Transport(message) => write!(formatter, "transport error: {message}"),
            Self::UnsupportedFrontend(kind) => {
                write!(formatter, "{} is not supported", kind.label())
            }
        }
    }
}

impl Error for AgentError {}

#[cfg(test)]
mod adapter_tests;

#[cfg(test)]
mod generation_tests;
