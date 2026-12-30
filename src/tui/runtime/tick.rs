use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::server::control::{HeartbeatEvent, HeartbeatWorker};
use crate::tui::App;
use crate::tui::modal_state::FlashKind;

/// Companion pointer reads are cheap but still throttled well below the
/// event-loop tick rate; retention spawns are throttled in memory to the
/// 6-hour cleanup cadence (the stamp file gates the real sweep).
const COMPANION_CHECK_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, PartialEq, Eq)]
struct KnownCompanion {
    pid: u32,
    generation: Option<String>,
    current_path: PathBuf,
}

struct CompanionState {
    last_check: Option<Instant>,
    last_cleanup_attempt: Option<Instant>,
    server: Option<KnownCompanion>,
    runner: Option<KnownCompanion>,
    available_update: Option<crate::tui::update_notice::AvailableUpdate>,
}

fn companion_state() -> &'static Mutex<CompanionState> {
    static STATE: OnceLock<Mutex<CompanionState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(CompanionState {
            last_check: None,
            last_cleanup_attempt: None,
            server: None,
            runner: None,
            available_update: None,
        })
    })
}

fn refresh_companion(
    label: &str,
    pointer_path: &std::path::Path,
    known: &mut Option<KnownCompanion>,
) {
    let live = crate::logging::index::read_live_active_pointer(pointer_path);
    match live {
        Some(pointer) => {
            let next = KnownCompanion {
                pid: pointer.pid,
                generation: pointer.generation.clone(),
                current_path: pointer.current_path.clone(),
            };
            if known.as_ref() == Some(&next) {
                return;
            }
            if let Some(previous) = known.take() {
                let ended_at = chrono::Local::now();
                crate::logging::mark_related_file_ended(&previous.current_path, ended_at);
                crate::logging::log(format!(
                    "tui logs companion rotated kind={label} previous_pid={} pid={}",
                    previous.pid, next.pid
                ));
            } else {
                crate::logging::log(format!(
                    "tui logs companion adopted kind={label} pid={}",
                    next.pid
                ));
            }
            for file in pointer.files {
                crate::logging::register_related_file(file);
            }
            *known = Some(next);
        }
        None => {
            if let Some(previous) = known.take() {
                crate::logging::mark_related_file_ended(
                    &previous.current_path,
                    chrono::Local::now(),
                );
                crate::logging::log(format!(
                    "tui logs companion ended kind={label} pid={}",
                    previous.pid
                ));
            }
        }
    }
}

enum UpdateProbe {
    Unchanged,
    Changed(Option<crate::tui::update_notice::AvailableUpdate>),
}

fn probe_update_if_changed(state: &mut CompanionState) -> UpdateProbe {
    let update = crate::startup_migration::home_dir().ok().and_then(|home| {
        crate::tui::update_notice::probe_available_update_at(&home, env!("CARGO_PKG_VERSION"))
    });
    if state.available_update == update {
        UpdateProbe::Unchanged
    } else {
        state.available_update.clone_from(&update);
        UpdateProbe::Changed(update)
    }
}

/// Adopt/rotate shared-server and runner companion logs and re-arm the
/// 6-hour retention sweep. Runs off in-memory throttles only (no `App`
/// fields), so the 50ms tick stays cheap and silent.
fn tick_log_companions(workspace_paths: &crate::workspace::WorkspacePaths) -> UpdateProbe {
    let now = Instant::now();
    let mut state = companion_state()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state
        .last_check
        .is_some_and(|last| now.duration_since(last) < COMPANION_CHECK_INTERVAL)
    {
        return UpdateProbe::Unchanged;
    }
    state.last_check = Some(now);
    let server_paths = crate::server::lifecycle::ServerPaths::default();
    refresh_companion(
        "server",
        &crate::logging::index::server_active_log_path(&server_paths),
        &mut state.server,
    );
    refresh_companion(
        "runner",
        &crate::logging::index::runner_active_log_path(workspace_paths),
        &mut state.runner,
    );
    let update_changed = probe_update_if_changed(&mut state);
    let cleanup_interval = Duration::from_secs(crate::logging::retention::CLEANUP_INTERVAL_SECS);
    if state
        .last_cleanup_attempt
        .is_none_or(|last| now.duration_since(last) >= cleanup_interval)
    {
        state.last_cleanup_attempt = Some(now);
        drop(state);
        let protected: HashSet<PathBuf> = crate::logging::session_files()
            .into_iter()
            .map(|file| file.path)
            .collect();
        let logs_dir = crate::logging::path()
            .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
            .unwrap_or_else(crate::logging::default_logs_dir);
        crate::logging::retention::spawn_background_cleanup_if_due(
            logs_dir,
            Some(server_paths.log()),
            protected,
        );
    }
    update_changed
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RecurringStage {
    TickOwnership,
    TickManualSessionsAndRefreshTasks,
    DrainServerHealthEvents,
    TickSkillSessions,
    TickReceiver,
    TickSyncStatusAndRefreshTasks,
    TickTriageGateAndRefreshTasks,
}

pub(super) const fn recurring_stages() -> [RecurringStage; 7] {
    [
        RecurringStage::TickOwnership,
        RecurringStage::TickManualSessionsAndRefreshTasks,
        RecurringStage::DrainServerHealthEvents,
        RecurringStage::TickSkillSessions,
        RecurringStage::TickReceiver,
        RecurringStage::TickSyncStatusAndRefreshTasks,
        RecurringStage::TickTriageGateAndRefreshTasks,
    ]
}

pub(super) fn tick(app: &mut App, server_lease: &HeartbeatWorker) {
    if let UpdateProbe::Changed(update) = tick_log_companions(app.context.workspace().paths()) {
        app.status.set_available_update(update);
    }
    app.tick_share();
    app.tick_removal();
    for stage in recurring_stages() {
        match stage {
            RecurringStage::TickOwnership => app.tick_ownership(),
            RecurringStage::TickManualSessionsAndRefreshTasks => {
                app.tick_manual_sessions();
            }
            RecurringStage::DrainServerHealthEvents => drain_server_health(app, server_lease),
            RecurringStage::TickSkillSessions => {
                app.poll_pending_launches();
                app.tick_skill_sessions();
            }
            RecurringStage::TickReceiver => app.tick_receiver(),
            RecurringStage::TickSyncStatusAndRefreshTasks => app.tick_sync_status(),
            RecurringStage::TickTriageGateAndRefreshTasks => app.tick_triage_gate(),
        }
    }
}

/// Runs before the receiver's stage, which then uses the result of the latest
/// heartbeat. The server may have gone since that heartbeat.
pub(in crate::tui) fn drain_server_health(app: &mut App, server_lease: &HeartbeatWorker) {
    app.receiver
        .set_server_registered(server_lease.registered());
    for event in server_lease.poll() {
        match event {
            HeartbeatEvent::Recovered(generation) => {
                app.services.ownership_work().run_soon();
                crate::logging::log(format!(
                    "shared server recovered at generation {generation}"
                ));
            }
            HeartbeatEvent::RecoveryFailed(error) => {
                crate::logging::log(format!("shared server recovery failed: {error}"));
                app.status.set_flash(FlashKind::Error(
                    "shared server unavailable; reconnecting".to_owned(),
                ));
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RefreshStage {
    AdvanceLogicalDay,
    ReloadTasks,
    CheckDailyTriageAfterRollover,
    ReportRefresh,
}

pub(super) const fn refresh_stages() -> [RefreshStage; 4] {
    [
        RefreshStage::AdvanceLogicalDay,
        RefreshStage::ReloadTasks,
        RefreshStage::CheckDailyTriageAfterRollover,
        RefreshStage::ReportRefresh,
    ]
}

pub(in crate::tui) fn refresh(app: &mut App) {
    let mut rolled = false;
    let mut reload = None;
    for stage in refresh_stages() {
        match stage {
            RefreshStage::AdvanceLogicalDay => {
                rolled = app.advance_triage_day(chrono::Local::now().naive_local());
            }
            RefreshStage::ReloadTasks => reload = Some(app.reload_tasks()),
            RefreshStage::CheckDailyTriageAfterRollover => {
                if rolled {
                    app.check_daily_triage();
                }
            }
            RefreshStage::ReportRefresh => {
                if rolled {
                    crate::logging::log("tui refresh logical day rolled over");
                }
                let flash = match reload
                    .take()
                    .expect("the refresh coordinator reloads tasks before reporting")
                {
                    Ok(()) => FlashKind::Info("✓ refreshed".to_owned()),
                    Err(error) => {
                        crate::logging::log(format!(
                            "tui refresh reload failed error={}",
                            crate::logging::format_error_chain(error.as_ref())
                        ));
                        FlashKind::Error(format!("⚠ reload failed: {error}"))
                    }
                };
                app.status.set_flash(flash);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RecurringStage, RefreshStage, recurring_stages, refresh_stages};

    #[test]
    fn recurring_coordinator_preserves_current_feature_order() {
        assert_eq!(
            recurring_stages(),
            [
                RecurringStage::TickOwnership,
                RecurringStage::TickManualSessionsAndRefreshTasks,
                RecurringStage::DrainServerHealthEvents,
                RecurringStage::TickSkillSessions,
                RecurringStage::TickReceiver,
                RecurringStage::TickSyncStatusAndRefreshTasks,
                RecurringStage::TickTriageGateAndRefreshTasks,
            ]
        );
    }

    #[test]
    fn manual_refresh_preserves_logical_day_then_task_refresh_order() {
        assert_eq!(
            refresh_stages(),
            [
                RefreshStage::AdvanceLogicalDay,
                RefreshStage::ReloadTasks,
                RefreshStage::CheckDailyTriageAfterRollover,
                RefreshStage::ReportRefresh,
            ]
        );
    }
}
