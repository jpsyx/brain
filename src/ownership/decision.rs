//! Pure ownership decisions. Everything uncertain protects the conversation.

use super::model::{AgentProcess, LaunchState, NativeConversation, Owner, TuiId};

/// What a probe saw at one process ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observed {
    Missing,
    Started(String),
    Unreadable,
}

/// What a probe saw of one process group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupEvidence {
    Empty,
    Present { leader: Observed },
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiLife {
    Live,
    Gone,
    /// Treated as live.
    Unknown,
}

/// Why nothing proves that an agent stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unproven {
    /// Its TUI ended before it recorded a process ID.
    NoProcessRecorded,
    /// The recorded process is gone, but its group is not empty.
    ChildrenRemain,
    /// A process has the recorded ID, and nothing proves that it is this agent.
    Unidentified,
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentLife {
    Stopped,
    /// Its guard holds its lock, so this is certainly the agent Brain started.
    Running,
    Unproven(Unproven),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimDecision {
    Grant,
    /// Take the claim over from this TUI's own reserved Main.
    Transfer,
    ClearThenGrant,
    StopThenDecideAgain,
    RefuseOpen,
    RefuseProtected(Unproven),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseDecision {
    Clear,
    AskToStop,
    RefuseLive,
    RefuseProtected(Unproven),
}

/// `lock_held` is `None` when the live lock could not be checked.
#[must_use]
pub fn tui_life(
    recorded: &AgentProcess,
    lock_held: Option<bool>,
    process: &Observed,
    superseded: bool,
) -> TuiLife {
    match lock_held {
        Some(true) => TuiLife::Live,
        None => TuiLife::Unknown,
        Some(false) if superseded => TuiLife::Gone,
        Some(false) => match (process, recorded.started.as_deref()) {
            (Observed::Missing, _) => TuiLife::Gone,
            (Observed::Started(now), Some(then)) if now != then => TuiLife::Gone,
            _ => TuiLife::Unknown,
        },
    }
}

/// Only meaningful once the launch's TUI is [`TuiLife::Gone`]. `guarded` is
/// `None` when the guard's lock could not be checked.
///
/// A start time can only prove that two processes differ. Equal ones prove
/// nothing: the system reports whole seconds, and an ID can come back sooner.
#[must_use]
pub fn agent_life(
    state: LaunchState,
    agent: Option<&AgentProcess>,
    guarded: Option<bool>,
    group: &GroupEvidence,
) -> AgentLife {
    if matches!(state, LaunchState::Claimed | LaunchState::Reserved) {
        return AgentLife::Stopped;
    }
    let Some(agent) = agent else {
        return AgentLife::Unproven(Unproven::NoProcessRecorded);
    };
    if guarded == Some(true) {
        return AgentLife::Running;
    }
    match group {
        GroupEvidence::Empty => AgentLife::Stopped,
        GroupEvidence::Unreadable => AgentLife::Unproven(Unproven::Unreadable),
        GroupEvidence::Present { leader } => match (leader, agent.started.as_deref()) {
            // The kernel does not reuse an ID while its group exists, so the
            // agent's group was empty when this other process started.
            (Observed::Started(now), Some(then)) if now != then => AgentLife::Stopped,
            (Observed::Started(_), _) => AgentLife::Unproven(Unproven::Unidentified),
            (Observed::Missing, _) => AgentLife::Unproven(Unproven::ChildrenRemain),
            (Observed::Unreadable, _) => AgentLife::Unproven(Unproven::Unreadable),
        },
    }
}

/// Decide a claim by launch `nonce` of `tui`. `owner` carries the lives of the
/// current owner's TUI and agent.
#[must_use]
pub fn claim_decision(
    nonce: &str,
    tui: TuiId,
    owner: Option<(&Owner, TuiLife, AgentLife)>,
) -> ClaimDecision {
    let Some((owner, tui_life, agent_life)) = owner else {
        return ClaimDecision::Grant;
    };
    if owner.launch.launch_nonce == nonce {
        return ClaimDecision::Grant;
    }
    other_launch_decision(tui, owner, tui_life, agent_life)
}

/// Also applies before a new launch has a nonce of its own.
pub(super) fn other_launch_decision(
    tui: TuiId,
    owner: &Owner,
    tui_life: TuiLife,
    agent_life: AgentLife,
) -> ClaimDecision {
    if owner.launch.tui_id == tui && owner.launch.state == LaunchState::Reserved {
        return ClaimDecision::Transfer;
    }
    match (tui_life, agent_life) {
        (TuiLife::Live | TuiLife::Unknown, _) => ClaimDecision::RefuseOpen,
        (TuiLife::Gone, AgentLife::Stopped) => ClaimDecision::ClearThenGrant,
        (TuiLife::Gone, AgentLife::Running) => ClaimDecision::StopThenDecideAgain,
        (TuiLife::Gone, AgentLife::Unproven(why)) => ClaimDecision::RefuseProtected(why),
    }
}

/// Decide `brain server release`. There is no answer that skips the proof.
#[must_use]
pub const fn release_decision(tui: TuiLife, agent: AgentLife) -> ReleaseDecision {
    match (tui, agent) {
        (TuiLife::Live | TuiLife::Unknown, _) => ReleaseDecision::RefuseLive,
        (TuiLife::Gone, AgentLife::Stopped) => ReleaseDecision::Clear,
        (TuiLife::Gone, AgentLife::Running) => ReleaseDecision::AskToStop,
        (TuiLife::Gone, AgentLife::Unproven(why)) => ReleaseDecision::RefuseProtected(why),
    }
}

/// The real session ID a launch may claim, or `None` for a placeholder.
#[must_use]
pub fn claimable(conversation: NativeConversation) -> Option<NativeConversation> {
    let id = conversation.native_id.trim();
    (!id.is_empty() && !id.starts_with("pending-receiver-")).then_some(conversation)
}
