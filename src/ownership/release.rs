//! What `brain server release`, **Clear a stuck session**, `brain killall` and a
//! downgrade do with the conversations of ended TUIs.

use serde::Serialize;

use super::decision::{
    AgentLife, ReleaseDecision, TuiLife, Unproven, agent_life, release_decision,
};
use super::handle::Home;
use super::model::{NativeConversation, Owner};
use super::recovery::{Judge, Reach, Settled, sweep};
use super::schema::{Record, RecordError};
use crate::agent::AgentKind;

/// How a launch without a session ID yet is named on the command line.
const LAUNCH_PREFIX: &str = "launch:";

/// What the user named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Session(NativeConversation),
    Launch { frontend: AgentKind, nonce: String },
}

impl Target {
    #[must_use]
    pub fn parse(frontend: AgentKind, id: &str) -> Self {
        id.strip_prefix(LAUNCH_PREFIX).map_or_else(
            || {
                Self::Session(NativeConversation {
                    frontend,
                    native_id: id.to_owned(),
                })
            },
            |nonce| Self::Launch {
                frontend,
                nonce: nonce.to_owned(),
            },
        )
    }

    fn find(&self, record: &Record) -> Result<Option<Owner>, RecordError> {
        match self {
            Self::Session(conversation) => record.owner_of(conversation),
            Self::Launch { frontend, nonce } if nonce.chars().count() >= 8 => {
                let matches: Vec<Owner> = record
                    .contents()?
                    .owners
                    .into_iter()
                    .filter(|owner| {
                        owner.launch.frontend == *frontend
                            && owner.launch.launch_nonce.starts_with(nonce.as_str())
                    })
                    .collect();
                if matches.len() == 1 {
                    Ok(matches.into_iter().next())
                } else {
                    Ok(matches
                        .into_iter()
                        .find(|owner| owner.launch.launch_nonce == *nonce))
                }
            }
            Self::Launch { .. } => Ok(None),
        }
    }
}

/// The two words that name `owner` for `brain server release`.
#[must_use]
pub fn address(owner: &Owner) -> String {
    let launch = &owner.launch;
    let id = launch.native_id.clone().unwrap_or_else(|| {
        let short = launch.launch_nonce.chars().take(8).collect::<String>();
        format!("{LAUNCH_PREFIX}{short}")
    });
    format!("{} {id}", launch.frontend.as_str())
}

/// Why a conversation of an ended TUI is still held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    AgentRunning,
    ProcessesRemain,
    Unidentified,
    RestartNeeded,
    Unknown,
}

impl Reason {
    #[must_use]
    pub const fn of(life: AgentLife) -> Option<Self> {
        match life {
            AgentLife::Stopped => None,
            AgentLife::Running => Some(Self::AgentRunning),
            AgentLife::Unproven(Unproven::ChildrenRemain) => Some(Self::ProcessesRemain),
            AgentLife::Unproven(Unproven::Unidentified) => Some(Self::Unidentified),
            AgentLife::Unproven(Unproven::NoProcessRecorded) => Some(Self::RestartNeeded),
            AgentLife::Unproven(Unproven::Unreadable) => Some(Self::Unknown),
        }
    }

    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::AgentRunning => "Its TUI ended and its agent is still running.",
            Self::ProcessesRemain => {
                "Its TUI ended and some of its processes may still be running."
            }
            Self::Unidentified => "Its TUI ended and a process that may be its agent is running.",
            Self::RestartNeeded => {
                "Its TUI ended while starting it. Restarting this computer clears it."
            }
            Self::Unknown => "Its TUI ended and the agent may still be running.",
        }
    }
}

/// A conversation that an ended TUI still holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckSession {
    pub target: Target,
    pub workspace: String,
    pub address: String,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Released {
    Cleared,
    NothingThere,
    Declined,
    InUse {
        workspace: String,
        title: String,
    },
    StillRunning,
    /// The recorded process is gone, but its group is not empty.
    ChildrenRemain(Vec<(u32, String)>),
    /// A process has the recorded ID, and nothing proves that it is the agent.
    Unidentified(Vec<(u32, String)>),
    /// No process ID was recorded.
    NeedsRestart,
    Unreadable,
}

impl Released {
    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::Cleared | Self::NothingThere | Self::Declined => 0,
            _ => 1,
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Cleared => "Cleared. The conversation can be opened again.".to_owned(),
            Self::NothingThere => "Nothing to clear.".to_owned(),
            Self::Declined => "Nothing changed.".to_owned(),
            Self::InUse { workspace, title } => {
                format!("This conversation is open in {workspace}, tab {title}. Close it there.")
            }
            Self::StillRunning => "The agent did not stop. Try again.".to_owned(),
            Self::ChildrenRemain(processes) | Self::Unidentified(processes) => format!(
                "Processes observed in the recorded group, with unverified ownership: {}. \
                 Brain did not stop them. Try again once the agent's processes have ended, \
                 or restart this computer.",
                list(processes)
            ),
            Self::NeedsRestart => "Brain cannot tell whether this agent stopped, because its TUI \
                                   ended while starting it. Restart this computer to clear it."
                .to_owned(),
            Self::Unreadable => {
                "Brain could not check this agent's processes. Try again.".to_owned()
            }
        }
    }
}

fn list(processes: &[(u32, String)]) -> String {
    if processes.is_empty() {
        return "a process".to_owned();
    }
    processes
        .iter()
        .map(|(pid, name)| format!("{name} ({pid})"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// All of these look at processes and may wait for one to end, so never call
/// them on the UI thread.
impl Home {
    /// Every launch whose TUI is gone and whose agent is not proven stopped.
    pub fn stuck(&self) -> Result<Vec<StuckSession>, RecordError> {
        let Some(record) = Record::open_read_only(&self.path, &self.boot_id)? else {
            return Ok(Vec::new());
        };
        let owners = record.contents()?.owners;
        drop(record);
        let judge = self.judge();
        let row = |owner: Owner| {
            if judge.tui(&owner.tui) != TuiLife::Gone {
                return None;
            }
            let reason = Reason::of(judge.agent(&owner))?;
            let address = address(&owner);
            let frontend = owner.launch.frontend;
            let target = match owner.launch.native_id {
                Some(native_id) => Target::Session(NativeConversation {
                    frontend,
                    native_id,
                }),
                None => Target::Launch {
                    frontend,
                    nonce: owner.launch.launch_nonce,
                },
            };
            Some(StuckSession {
                target,
                workspace: owner.tui.workspace_name,
                address,
                reason,
            })
        };
        Ok(owners.into_iter().filter_map(row).collect())
    }

    /// Clear one conversation once its agent is proven stopped. `confirm` is
    /// asked before a running agent is stopped. Opens the record for writing
    /// only when it is about to clear something.
    pub fn release(
        &self,
        target: &Target,
        confirm: &mut dyn FnMut(&Owner) -> bool,
    ) -> Result<Released, RecordError> {
        let Some(record) = Record::open_read_only(&self.path, &self.boot_id)? else {
            return Ok(Released::NothingThere);
        };
        let file = record.file.clone();
        let Some(owner) = target.find(&record)? else {
            return Ok(Released::NothingThere);
        };
        drop(record);
        let judge = self.judge();
        let tui = judge.tui(&owner.tui);
        if tui != TuiLife::Gone {
            return Ok(in_use(owner));
        }
        let reach = match release_decision(tui, judge.agent(&owner)) {
            ReleaseDecision::RefuseLive => return Ok(in_use(owner)),
            ReleaseDecision::RefuseProtected(why) => return Ok(protected(why, &judge, &owner)),
            ReleaseDecision::AskToStop if !confirm(&owner) => return Ok(Released::Declined),
            ReleaseDecision::Clear => Reach::ClearStopped,
            ReleaseDecision::AskToStop => Reach::StopIdentified,
        };
        file.require_current()?;
        let mut record = Record::open(&self.path, &self.boot_id)?;
        if record.file.identity != file.identity {
            return Err(RecordError::Lost);
        }
        let settled = judge.settle(&owner, reach, &mut record)?;
        Ok(match settled {
            Settled::Cleared => {
                record.remove_idle_tui(owner.tui.tui_id)?;
                Released::Cleared
            }
            // Another recovery settled it, or a TUI took it, during the wait.
            Settled::Changed => match target.find(&record)? {
                None => Released::Cleared,
                Some(now) if judge.tui(&now.tui) == TuiLife::Gone => match judge.agent(&now) {
                    AgentLife::Unproven(why) => protected(why, &judge, &now),
                    AgentLife::Running | AgentLife::Stopped => Released::StillRunning,
                },
                Some(now) => in_use(now),
            },
            Settled::InUse => in_use(owner),
            Settled::StillRunning => Released::StillRunning,
            Settled::Protected(why) => protected(why, &judge, &owner),
        })
    }

    /// Stop every agent of an ended TUI that can be identified, and clear what
    /// is proven stopped. Returns what is left.
    pub fn clear_all(&self) -> Result<Vec<StuckSession>, RecordError> {
        if let Some(record) = Record::open_read_only(&self.path, &self.boot_id)? {
            let file = record.file.clone();
            drop(record);
            file.require_current()?;
            let mut record = Record::open(&self.path, &self.boot_id)?;
            if record.file.identity != file.identity {
                return Err(RecordError::Lost);
            }
            sweep(&mut record, &self.judge(), Reach::StopIdentified, |_| true)?;
        }
        self.stuck()
    }
}

fn in_use(owner: Owner) -> Released {
    Released::InUse {
        workspace: owner.tui.workspace_name,
        title: owner.launch.tab_title,
    }
}

fn protected(why: Unproven, judge: &Judge<'_>, owner: &Owner) -> Released {
    let Some(agent) = &owner.launch.agent else {
        return Released::NeedsRestart;
    };
    match why {
        Unproven::NoProcessRecorded => return Released::NeedsRestart,
        Unproven::Unreadable => return Released::Unreadable,
        Unproven::ChildrenRemain | Unproven::Unidentified => {}
    }
    let evidence = || {
        let guarded = judge.guards.is_held(&owner.launch.launch_nonce);
        let group = judge.probe.group(agent.pid);
        let life = agent_life(owner.launch.state, Some(agent), guarded, &group);
        (group, life)
    };
    let before = evidence();
    if before.1 != AgentLife::Unproven(why) {
        return Released::Unreadable;
    }
    let Some(members) = judge.probe.members(agent.pid) else {
        return Released::Unreadable;
    };
    if evidence() != before {
        return Released::Unreadable;
    }
    match why {
        Unproven::ChildrenRemain => Released::ChildrenRemain(members),
        Unproven::Unidentified => Released::Unidentified(members),
        Unproven::NoProcessRecorded | Unproven::Unreadable => Released::Unreadable,
    }
}
