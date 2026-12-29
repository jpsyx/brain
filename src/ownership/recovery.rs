//! Clearing what dead TUIs left behind, and stopping their agents.

use std::path::Path;
use std::time::{Duration, Instant};

use super::decision::{
    AgentLife, GroupEvidence, Observed, TuiLife, Unproven, agent_life, tui_life,
};
use super::guard::Guards;
use super::handle::Ownership;
use super::model::{LaunchState, Owner, TuiRow};
use super::process::ProcessProbe;
use super::schema::{Record, RecordError};

/// Longer than all the stages of a guard's stop together.
const STOP_LIMIT: Duration = Duration::from_secs(4);
const POLL: Duration = Duration::from_millis(15);

/// How far recovery may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    ClearStopped,
    StopIdentified,
}

/// What became of one launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Cleared,
    /// Its TUI is live, or not proven gone.
    InUse,
    /// Identified and running, and `reach` did not allow stopping it.
    StillRunning,
    Protected(Unproven),
    /// The record moved on since it was read.
    Changed,
}

/// Short record operations. Implementations release their locks before returning
/// so settlement can probe and wait between calls.
pub trait SettlementStore {
    fn current(&mut self, owner: &Owner) -> Result<bool, RecordError>;
    fn clear(&mut self, owner: &Owner) -> Result<bool, RecordError>;
}

impl SettlementStore for Record {
    fn current(&mut self, owner: &Owner) -> Result<bool, RecordError> {
        Ok(self.launch(&owner.launch.launch_nonce)?.as_ref() == Some(owner))
    }

    fn clear(&mut self, owner: &Owner) -> Result<bool, RecordError> {
        self.clear(&owner.launch.launch_nonce, owner.launch.revision)
    }
}

impl SettlementStore for Ownership {
    fn current(&mut self, owner: &Owner) -> Result<bool, RecordError> {
        self.with_record(|record| record.current(owner))
    }

    fn clear(&mut self, owner: &Owner) -> Result<bool, RecordError> {
        self.with_record(|record| SettlementStore::clear(record, owner))
    }
}

/// Judges launches with real evidence. Never call it on the UI thread or while
/// a transaction is open.
pub struct Judge<'a> {
    pub home: &'a Path,
    pub probe: &'a dyn ProcessProbe,
    pub guards: Guards,
    pub lock_held: &'a dyn Fn(&Path, &str) -> Option<bool>,
}

impl Judge<'_> {
    #[must_use]
    pub fn tui(&self, tui: &TuiRow) -> TuiLife {
        let held = (self.lock_held)(self.home, &tui.live_lock);
        // Only a released, non-superseded lock needs a process probe.
        let process = if held == Some(false) && !tui.superseded {
            self.probe.started(tui.process.pid)
        } else {
            Observed::Unreadable
        };
        tui_life(&tui.process, held, &process, tui.superseded)
    }

    #[must_use]
    pub fn agent(&self, owner: &Owner) -> AgentLife {
        let launch = &owner.launch;
        let unseen = GroupEvidence::Unreadable;
        let started = !matches!(launch.state, LaunchState::Claimed | LaunchState::Reserved);
        let Some(agent) = launch.agent.as_ref().filter(|_| started) else {
            return agent_life(launch.state, None, None, &unseen);
        };
        // The guard first: if it ends after this, the group shows the rest.
        let guarded = self.guards.is_held(&launch.launch_nonce);
        let group = match guarded {
            Some(true) => unseen,
            _ => self.probe.group(agent.pid),
        };
        agent_life(launch.state, Some(agent), guarded, &group)
    }

    /// Clear `owner` once its agent is proven stopped. Record operations are
    /// separate from probes and waits, including the final check before stop I/O.
    pub fn settle(
        &self,
        owner: &Owner,
        reach: Reach,
        store: &mut impl SettlementStore,
    ) -> Result<Settled, RecordError> {
        if self.tui(&owner.tui) != TuiLife::Gone {
            return Ok(Settled::InUse);
        }
        let mut life = self.agent(owner);
        if life == AgentLife::Running {
            if reach == Reach::ClearStopped {
                return Ok(Settled::StillRunning);
            }
            if !store.current(owner)? {
                return Ok(Settled::Changed);
            }
            life = self.stop(owner);
        }
        match life {
            AgentLife::Stopped => {
                if !store.clear(owner)? {
                    return Ok(Settled::Changed);
                }
                self.guards.remove(&owner.launch.launch_nonce);
                Ok(Settled::Cleared)
            }
            AgentLife::Running => Ok(Settled::StillRunning),
            AgentLife::Unproven(why) => Ok(Settled::Protected(why)),
        }
    }

    /// Ask the agent's guard to stop it, and wait for proof. This process never
    /// signals an agent: it could not prove whom a process ID belongs to at the
    /// moment of the signal.
    fn stop(&self, owner: &Owner) -> AgentLife {
        if self
            .guards
            .request_stop(&owner.launch.launch_nonce)
            .is_err()
        {
            return AgentLife::Running;
        }
        let deadline = Instant::now() + STOP_LIMIT;
        loop {
            // While a group ends, its evidence can be unclear for a moment.
            let life = self.agent(owner);
            if life == AgentLife::Stopped || Instant::now() > deadline {
                return life;
            }
            std::thread::sleep(POLL);
        }
    }
}

/// Settle every launch `include` accepts, then drop TUIs that are gone and own
/// nothing. Takes its own [`Record`], because stopping an agent can take seconds.
pub fn sweep(
    record: &mut Record,
    judge: &Judge<'_>,
    reach: Reach,
    include: impl Fn(&Owner) -> bool,
) -> Result<Vec<(Owner, Settled)>, RecordError> {
    let contents = record.contents()?;
    let owners = contents
        .owners
        .into_iter()
        .filter(include)
        .map(|owner| (owner, reach));
    sweep_snapshot(record, judge, owners, &contents.tuis)
}

/// A downgrade can preflight different stop permissions for each owner.
/// Settlement still checks current evidence and the original launch before I/O.
pub(crate) fn sweep_snapshot(
    record: &mut Record,
    judge: &Judge<'_>,
    owners: impl IntoIterator<Item = (Owner, Reach)>,
    tuis: &[TuiRow],
) -> Result<Vec<(Owner, Settled)>, RecordError> {
    let mut results = Vec::new();
    for (owner, reach) in owners {
        record.file.require_current()?;
        let settled = judge.settle(&owner, reach, record)?;
        results.push((owner, settled));
    }
    for tui in tuis {
        record.file.require_current()?;
        if judge.tui(tui) == TuiLife::Gone {
            record.remove_idle_tui(tui.tui_id)?;
        }
    }
    Ok(results)
}
