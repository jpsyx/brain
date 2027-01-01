use super::{Activity, RecordState, Report, ServerState, TuiReport};
use crate::ownership::schema::{BUSY, DAMAGED, LOST};
use crate::theme::Theme;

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
