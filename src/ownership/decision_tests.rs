use super::decision::{
    AgentLife, ClaimDecision, GroupEvidence, Observed, ReleaseDecision, TuiLife, Unproven,
    agent_life, claim_decision, claimable, release_decision, tui_life,
};
use super::model::{
    AgentProcess, LaunchRow, LaunchState, NativeConversation, Owner, SessionRole, TuiId, TuiRow,
};
use crate::agent::AgentKind;

fn process(started: Option<&str>) -> AgentProcess {
    AgentProcess {
        pid: 4242,
        started: started.map(str::to_owned),
    }
}

fn started(text: &str) -> Observed {
    Observed::Started(text.to_owned())
}

fn owner(tui_id: TuiId, nonce: &str, state: LaunchState) -> Owner {
    Owner {
        launch: LaunchRow {
            launch_nonce: nonce.to_owned(),
            tui_id,
            workspace_id: "w".to_owned(),
            instance_id: None,
            tab_title: "Main".to_owned(),
            role: SessionRole::Main,
            frontend: AgentKind::Claude,
            native_id: None,
            state,
            agent: None,
            revision: 1,
        },
        tui: TuiRow {
            tui_id,
            workspace_id: "w".to_owned(),
            workspace_name: "brain".to_owned(),
            brain_version: "0.0.0".to_owned(),
            process: process(Some("then")),
            live_lock: "tui.lock".to_owned(),
            started_at: 1,
            superseded: false,
        },
    }
}

#[test]
fn a_tui_is_gone_only_with_proof() {
    let then = process(Some("then"));
    for (lock_held, observed, superseded, expected) in [
        (Some(true), Observed::Missing, false, TuiLife::Live),
        (Some(true), Observed::Missing, true, TuiLife::Live),
        (Some(false), Observed::Missing, false, TuiLife::Gone),
        (Some(false), started("later"), false, TuiLife::Gone),
        (Some(false), started("then"), true, TuiLife::Gone),
        (Some(false), started("then"), false, TuiLife::Unknown),
        (Some(false), Observed::Unreadable, false, TuiLife::Unknown),
        (None, Observed::Missing, false, TuiLife::Unknown),
        (None, started("then"), true, TuiLife::Unknown),
    ] {
        let life = tui_life(&then, lock_held, &observed, superseded);
        assert_eq!(life, expected, "{lock_held:?} {observed:?} {superseded}");
    }
    // An unrecorded start time never proves that an ID was reused.
    assert_eq!(
        tui_life(&process(None), Some(false), &started("later"), false),
        TuiLife::Unknown
    );
}

#[test]
fn an_agent_is_stopped_only_with_proof() {
    let recorded = process(Some("then"));
    let unknown = process(None);
    let present = |leader| GroupEvidence::Present { leader };
    let unproven = AgentLife::Unproven;
    let free = Some(false);
    for (agent, guarded, group, expected) in [
        (&recorded, free, GroupEvidence::Empty, AgentLife::Stopped),
        (&recorded, None, GroupEvidence::Empty, AgentLife::Stopped),
        (
            &recorded,
            free,
            present(started("later")),
            AgentLife::Stopped,
        ),
        // The guard alone identifies a running agent, whatever else is seen.
        (
            &recorded,
            Some(true),
            present(started("then")),
            AgentLife::Running,
        ),
        (
            &unknown,
            Some(true),
            GroupEvidence::Unreadable,
            AgentLife::Running,
        ),
        // The same second is not the same process.
        (
            &recorded,
            free,
            present(started("then")),
            unproven(Unproven::Unidentified),
        ),
        (
            &recorded,
            None,
            present(started("then")),
            unproven(Unproven::Unidentified),
        ),
        (
            &unknown,
            free,
            present(started("later")),
            unproven(Unproven::Unidentified),
        ),
        (
            &recorded,
            free,
            present(Observed::Missing),
            unproven(Unproven::ChildrenRemain),
        ),
        (
            &recorded,
            free,
            present(Observed::Unreadable),
            unproven(Unproven::Unreadable),
        ),
        (
            &recorded,
            free,
            GroupEvidence::Unreadable,
            unproven(Unproven::Unreadable),
        ),
    ] {
        for state in [
            LaunchState::Spawning,
            LaunchState::Running,
            LaunchState::Stopping,
        ] {
            let life = agent_life(state, Some(agent), guarded, &group);
            assert_eq!(life, expected, "{state:?} {guarded:?} {group:?}");
        }
    }
}

#[test]
fn a_launch_without_a_process_is_stopped_only_when_none_was_started() {
    let life = |state| agent_life(state, None, None, &GroupEvidence::Unreadable);
    assert_eq!(life(LaunchState::Claimed), AgentLife::Stopped);
    assert_eq!(life(LaunchState::Reserved), AgentLife::Stopped);
    for state in [LaunchState::Spawning, LaunchState::Running] {
        assert_eq!(
            life(state),
            AgentLife::Unproven(Unproven::NoProcessRecorded)
        );
    }
}

#[test]
fn a_conversation_has_one_owner() {
    let mine = TuiId::new();
    let other = TuiId::new();
    let decide = |owner: &Owner, tui, agent| claim_decision("new", mine, Some((owner, tui, agent)));
    let running = owner(other, "old", LaunchState::Running);

    assert_eq!(claim_decision("new", mine, None), ClaimDecision::Grant);
    assert_eq!(
        decide(
            &owner(mine, "new", LaunchState::Running),
            TuiLife::Live,
            AgentLife::Running
        ),
        ClaimDecision::Grant
    );
    assert_eq!(
        decide(
            &owner(mine, "old", LaunchState::Reserved),
            TuiLife::Live,
            AgentLife::Stopped
        ),
        ClaimDecision::Transfer
    );
    for (tui, agent, expected) in [
        (TuiLife::Live, AgentLife::Running, ClaimDecision::RefuseOpen),
        (
            TuiLife::Unknown,
            AgentLife::Stopped,
            ClaimDecision::RefuseOpen,
        ),
        (
            TuiLife::Gone,
            AgentLife::Stopped,
            ClaimDecision::ClearThenGrant,
        ),
        (
            TuiLife::Gone,
            AgentLife::Running,
            ClaimDecision::StopThenDecideAgain,
        ),
        (
            TuiLife::Gone,
            AgentLife::Unproven(Unproven::ChildrenRemain),
            ClaimDecision::RefuseProtected(Unproven::ChildrenRemain),
        ),
    ] {
        assert_eq!(decide(&running, tui, agent), expected);
    }
    // Reserved belongs to its TUI, and to nobody else while that TUI lives.
    assert_eq!(
        decide(
            &owner(other, "old", LaunchState::Reserved),
            TuiLife::Live,
            AgentLife::Stopped
        ),
        ClaimDecision::RefuseOpen
    );
}

#[test]
fn a_manual_release_needs_the_same_proof() {
    for why in [
        Unproven::NoProcessRecorded,
        Unproven::ChildrenRemain,
        Unproven::Unidentified,
        Unproven::Unreadable,
    ] {
        assert_eq!(
            release_decision(TuiLife::Gone, AgentLife::Unproven(why)),
            ReleaseDecision::RefuseProtected(why)
        );
    }
    assert_eq!(
        release_decision(TuiLife::Gone, AgentLife::Stopped),
        ReleaseDecision::Clear
    );
    assert_eq!(
        release_decision(TuiLife::Gone, AgentLife::Running),
        ReleaseDecision::AskToStop
    );
    assert_eq!(
        release_decision(TuiLife::Unknown, AgentLife::Stopped),
        ReleaseDecision::RefuseLive
    );
    assert_eq!(
        release_decision(TuiLife::Live, AgentLife::Stopped),
        ReleaseDecision::RefuseLive
    );
}

#[test]
fn a_placeholder_is_never_a_conversation() {
    let named = |id: &str| NativeConversation {
        frontend: AgentKind::Codex,
        native_id: id.to_owned(),
    };
    assert_eq!(claimable(named("pending-receiver-1")), None);
    assert_eq!(claimable(named(" ")), None);
    assert!(claimable(named("0199a7c4-55d2-7c31-8f0a-2f9f2f0f7a10")).is_some());
}
