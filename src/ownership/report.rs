//! What `brain server status` and `brain receiver status` show.
//!
//! Built from the record and the server's list of registrations. It holds no
//! message text, address, credential, lease, ingress ID or path.

use serde::Serialize;

use super::decision::{AgentLife, TuiLife};
use super::handle::Home;
use super::model::{LaunchState, Owner, SessionRole, TuiId, TuiRow};
use super::release::{Reason, address};
use super::schema::{BUSY, DAMAGED, LOST, Record, RecordError};
use super::store::Contents;
use crate::theme::Theme;

pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// One TUI as the running server sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    pub tui_id: String,
    pub receiver_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerView {
    NotRunning,
    DifferentVersion {
        pid: u32,
    },
    /// `omitted` means the list was not received: too long, or the request failed.
    Running {
        pid: u32,
        live: Vec<Registered>,
        omitted: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServerState {
    Running,
    NotRunning,
    DifferentVersion,
}

/// Without a readable record, the TUIs and conversations are unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecordState {
    Readable,
    Damaged,
    Lost,
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Activity {
    Off,
    Idle,
    AnsweringEmail,
    AnsweringSms,
    WaitingForServer,
    Unknown,
}

impl Activity {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Idle => "idle",
            Self::AnsweringEmail => "answering an email",
            Self::AnsweringSms => "answering an SMS",
            Self::WaitingForServer => "waiting for the server",
            Self::Unknown => "unknown",
        }
    }

    /// `registered` is `None` when the server could not say.
    const fn of(answering: Option<SessionRole>, enabled: bool, registered: Option<bool>) -> Self {
        match (answering, enabled, registered) {
            (Some(SessionRole::Email), _, _) => Self::AnsweringEmail,
            (Some(_), _, _) => Self::AnsweringSms,
            (None, false, _) => Self::Off,
            (None, true, Some(false)) => Self::WaitingForServer,
            (None, true, _) => Self::Idle,
        }
    }
}

/// The TUI whose receiver serves a workspace, and what it is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceiverOwner {
    pub tui_id: TuiId,
    pub activity: Activity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub server: ServerReport,
    pub record: RecordState,
    pub tuis: Vec<TuiReport>,
    pub needs_attention: Vec<StuckReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerReport {
    pub state: ServerState,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TuiReport {
    pub workspace: String,
    pub workspace_id: String,
    pub tui_id: String,
    pub pid: u32,
    pub brain_version: String,
    /// `null` when the server could not say.
    pub registered: Option<bool>,
    pub receiver: Activity,
    pub sessions: Vec<SessionReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionReport {
    pub role: &'static str,
    pub title: String,
    pub frontend: &'static str,
    pub session_id: Option<String>,
    pub state: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StuckReport {
    pub workspace: String,
    pub workspace_id: String,
    pub frontend: &'static str,
    pub session_id: Option<String>,
    pub reason: Reason,
    pub release_command: String,
}

impl Home {
    /// Reads only. Starts nothing, writes nothing and creates no file.
    /// `receiver_enabled` reads the registry, for TUIs the server did not list.
    #[must_use]
    pub fn report(&self, server: &ServerView, receiver_enabled: &dyn Fn(&str) -> bool) -> Report {
        let (contents, record) = match self.contents() {
            Ok(contents) => (contents, RecordState::Readable),
            Err(RecordError::Damaged(_)) => (Contents::default(), RecordState::Damaged),
            Err(RecordError::Lost) => (Contents::default(), RecordState::Lost),
            Err(RecordError::Busy | RecordError::Unavailable(_)) => {
                (Contents::default(), RecordState::Busy)
            }
        };
        let judge = self.judge();
        let report = build(
            &contents,
            server,
            &|tui| judge.tui(tui),
            &|owner| judge.agent(owner),
            receiver_enabled,
        );
        Report { record, ..report }
    }

    /// The live TUI of `workspace_id`. Looks at files only, never at processes.
    pub fn receiver_owner(
        &self,
        workspace_id: &str,
        enabled: bool,
        registered: &dyn Fn(TuiId) -> Option<bool>,
    ) -> Result<Option<ReceiverOwner>, RecordError> {
        let contents = self.contents()?;
        let (mut live, mut unchecked) = (None, false);
        for tui in &contents.tuis {
            if tui.workspace_id != workspace_id {
                continue;
            }
            match (self.lock_held)(&self.path, &tui.live_lock) {
                Some(true) => {
                    live = Some(tui);
                    break;
                }
                Some(false) => {}
                None => unchecked = true,
            }
        }
        if live.is_none() && unchecked {
            return Err(RecordError::Unavailable(
                "a TUI's live lock could not be checked".to_owned(),
            ));
        }
        Ok(live.map(|tui| {
            let answering = answering(tui, &contents);
            let registered = registered(tui.tui_id);
            let activity = if answering.is_none() && enabled && registered.is_none() {
                Activity::Unknown
            } else {
                Activity::of(answering, enabled, registered)
            };
            ReceiverOwner {
                tui_id: tui.tui_id,
                activity,
            }
        }))
    }

    fn contents(&self) -> Result<Contents, RecordError> {
        Record::open_read_only(&self.path, &self.boot_id)?
            .map_or_else(|| Ok(Contents::default()), |record| record.contents())
    }
}

/// The email or SMS that `tui` answers now.
fn answering(tui: &TuiRow, contents: &Contents) -> Option<SessionRole> {
    contents
        .owners
        .iter()
        .filter(|owner| owner.launch.tui_id == tui.tui_id)
        .map(|owner| owner.launch.role)
        .find(|role| matches!(role, SessionRole::Email | SessionRole::Sms))
}

pub(super) fn build(
    contents: &Contents,
    server: &ServerView,
    tui_life: &dyn Fn(&TuiRow) -> TuiLife,
    agent_life: &dyn Fn(&Owner) -> AgentLife,
    receiver_enabled: &dyn Fn(&str) -> bool,
) -> Report {
    let gone = |tui: &TuiRow| tui_life(tui) == TuiLife::Gone;
    let mut tuis = contents
        .tuis
        .iter()
        .filter(|tui| !gone(tui))
        .map(|tui| tui_report(tui, contents, server, receiver_enabled))
        .collect::<Vec<_>>();
    tuis.sort_by(|left, right| left.workspace.cmp(&right.workspace));
    let needs_attention = contents
        .owners
        .iter()
        .filter(|owner| gone(&owner.tui))
        .filter_map(|owner| stuck_report(owner, agent_life(owner)))
        .collect();
    let (state, pid) = match server {
        ServerView::NotRunning => (ServerState::NotRunning, None),
        ServerView::DifferentVersion { pid } => (ServerState::DifferentVersion, Some(*pid)),
        ServerView::Running { pid, .. } => (ServerState::Running, Some(*pid)),
    };
    Report {
        schema_version: REPORT_SCHEMA_VERSION,
        server: ServerReport { state, pid },
        record: RecordState::Readable,
        tuis,
        needs_attention,
    }
}

fn tui_report(
    tui: &TuiRow,
    contents: &Contents,
    server: &ServerView,
    receiver_enabled: &dyn Fn(&str) -> bool,
) -> TuiReport {
    let id = tui.tui_id.to_string();
    let found = match server {
        ServerView::Running { live, .. } => live.iter().find(|live| live.tui_id == id),
        _ => None,
    };
    let registered = match server {
        ServerView::DifferentVersion { .. } => None,
        ServerView::Running { omitted: true, .. } if found.is_none() => None,
        _ => Some(found.is_some()),
    };
    let enabled = found.map_or_else(
        || receiver_enabled(&tui.workspace_id),
        |found| found.receiver_enabled,
    );
    let sessions = contents
        .owners
        .iter()
        .filter(|owner| owner.launch.tui_id == tui.tui_id)
        .map(session_report)
        .collect();
    TuiReport {
        workspace: tui.workspace_name.clone(),
        workspace_id: tui.workspace_id.clone(),
        tui_id: id,
        pid: tui.process.pid,
        brain_version: tui.brain_version.clone(),
        registered,
        receiver: Activity::of(answering(tui, contents), enabled, registered),
        sessions,
    }
}

fn session_report(owner: &Owner) -> SessionReport {
    let launch = &owner.launch;
    SessionReport {
        role: launch.role.as_str(),
        title: launch.tab_title.clone(),
        frontend: launch.frontend.as_str(),
        session_id: launch.native_id.clone(),
        state: match launch.state {
            LaunchState::Claimed | LaunchState::Spawning => "starting",
            LaunchState::Running => "running",
            LaunchState::Stopping => "stopping",
            LaunchState::Reserved => "reserved",
        },
    }
}

fn stuck_report(owner: &Owner, life: AgentLife) -> Option<StuckReport> {
    let reason = Reason::of(life)?;
    Some(StuckReport {
        workspace: owner.tui.workspace_name.clone(),
        workspace_id: owner.launch.workspace_id.clone(),
        frontend: owner.launch.frontend.as_str(),
        session_id: owner.launch.native_id.clone(),
        reason,
        release_command: format!("brain server release {}", address(owner)),
    })
}

/// The text form of `report`.
#[must_use]
pub fn render(report: &Report, theme: Theme) -> String {
    let mut lines = vec![match report.server.state {
        ServerState::Running => theme.success("Brain server  running"),
        ServerState::NotRunning => theme.muted("Brain server  not running"),
        ServerState::DifferentVersion => theme.warning("Brain server  running a different version"),
    }];
    if let Some(pid) = report.server.pid {
        lines.push(format!(
            "{}       {}",
            theme.muted("Process"),
            theme.value(&pid.to_string())
        ));
    }
    if report.server.state == ServerState::DifferentVersion {
        lines.push(theme.muted("Close every Brain TUI, then start Brain again."));
    }
    lines.push(match report.record {
        RecordState::Readable => format!(
            "{}     {}",
            theme.muted("Live TUIs"),
            theme.value(&report.tuis.len().to_string())
        ),
        RecordState::Damaged => theme.warning(DAMAGED),
        RecordState::Lost => theme.warning(LOST),
        RecordState::Busy => theme.warning(BUSY),
    });
    let mut workspace = None;
    for tui in &report.tuis {
        if workspace != Some(&tui.workspace) {
            lines.extend([String::new(), theme.heading(&tui.workspace)]);
            workspace = Some(&tui.workspace);
        }
        lines.extend(tui_lines(tui, theme));
    }
    if !report.needs_attention.is_empty() {
        lines.extend([String::new(), theme.warning("Needs attention")]);
        for stuck in &report.needs_attention {
            let id = stuck.session_id.as_deref().unwrap_or("not known yet");
            lines.push(format!("  {}  {}  {id}", stuck.workspace, stuck.frontend));
            lines.push(format!("    {}", stuck.reason.text()));
            lines.push(format!(
                "    {} {}",
                theme.muted("Check it with:"),
                theme.accent(&stuck.release_command)
            ));
        }
    }
    lines.join("\n")
}

fn tui_lines(tui: &TuiReport, theme: Theme) -> Vec<String> {
    let mut lines = vec![format!(
        "  TUI {}  {}",
        theme.value(tui.tui_id.get(..8).unwrap_or(&tui.tui_id)),
        theme.muted(&format!("process {}, Brain {}", tui.pid, tui.brain_version)),
    )];
    if tui.registered == Some(false) {
        lines.push(format!(
            "    {}",
            theme.warning("reconnecting to the server")
        ));
    }
    let receiver = match tui.receiver {
        Activity::Off => "off".to_owned(),
        activity => format!("on, {}", activity.label()),
    };
    lines.push(format!("    {} {receiver}", theme.muted("Receiver   ")));
    if tui.sessions.is_empty() {
        lines.push(format!("    {}", theme.muted("No open sessions")));
    }
    for session in &tui.sessions {
        let id = session.session_id.as_deref().unwrap_or("not known yet");
        let state = match session.state {
            "reserved" => "closed, kept for this TUI",
            state => state,
        };
        let title = match session.role {
            "additional" | "skill" => format!("   \"{}\"", session.title),
            _ => String::new(),
        };
        lines.push(format!(
            "    {} {:<7} {id:<36}  {state}{title}",
            theme.muted(&format!("{:<11}", role_text(session.role))),
            session.frontend,
        ));
    }
    lines
}

fn role_text(role: &str) -> &'static str {
    match role {
        "main" => "Main",
        "additional" => "Additional",
        "skill" => "Skill",
        "email" => "Email",
        _ => "SMS",
    }
}
