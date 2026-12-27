use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt as _;

use fs2::FileExt as _;

use super::*;

#[test]
fn live_guard_reports_active_instance_and_cleans_up_on_drop() {
    let temp_home = tempfile::tempdir().unwrap();
    let workspace_id = WorkspaceId::new();
    let guard = LiveGuard::register_tui(temp_home.path(), workspace_id, "brain").unwrap();
    let live = scan_live_instances(temp_home.path()).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].kind, LiveKind::Tui);
    assert_eq!(live[0].pid, std::process::id());
    assert_eq!(live[0].compat_epoch, RUNTIME_COMPAT_EPOCH);
    assert_eq!(live[0].workspace_id, Some(workspace_id));
    assert_eq!(live[0].workspace_name.as_deref(), Some("brain"));

    drop(guard);
    assert!(scan_live_instances(temp_home.path()).unwrap().is_empty());
}

#[test]
fn stale_unlocked_record_is_reaped_on_scan() {
    let temp_home = tempfile::tempdir().unwrap();
    let live_directory = prepare_live_dir(temp_home.path()).unwrap();
    let stale = live_directory.join("tui-999999-stale.lock");
    fs::write(
        &stale,
        r#"{"schema_version":1,"kind":"tui","pid":999999,"version":"0.114.0","compat_epoch":1}"#,
    )
    .unwrap();

    let live = scan_live_instances(temp_home.path()).unwrap();
    assert!(live.is_empty());
    assert!(!stale.exists());
}

#[test]
fn corrupt_locked_record_falls_back_conservatively_to_epoch_zero() {
    let temp_home = tempfile::tempdir().unwrap();
    let live_directory = prepare_live_dir(temp_home.path()).unwrap();
    let path = live_directory.join("server-42-corrupt.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    file.try_lock_exclusive().unwrap();
    fs::write(&path, b"not json").unwrap();

    let live = scan_live_instances(temp_home.path()).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].kind, LiveKind::Server);
    assert_eq!(live[0].compat_epoch, 0);
    drop(file);
}

#[test]
fn legacy_tui_lock_and_server_record_report_epoch_zero_and_deduplicate_with_live_guards() {
    let temp_home = tempfile::tempdir().unwrap();
    let my_pid = std::process::id();
    let tui_lock = temp_home
        .path()
        .join(".cache/brain/workspaces/ws-1/tui.lock");
    fs::create_dir_all(tui_lock.parent().unwrap()).unwrap();
    fs::write(&tui_lock, format!("{my_pid}\n")).unwrap();

    let server_record = temp_home.path().join(".cache/brain/server/process.json");
    fs::create_dir_all(server_record.parent().unwrap()).unwrap();
    let record = crate::server::lifecycle::ProcessRecord {
        pid: my_pid,
        port: 8787,
        generation: crate::server::lifecycle::ServerGeneration::new(),
        started_at: "2026-12-09T00:00:00Z".to_owned(),
    };
    fs::write(&server_record, serde_json::to_vec(&record).unwrap()).unwrap();

    let legacy_only = scan_live_instances(temp_home.path()).unwrap();
    assert_eq!(legacy_only.len(), 2);
    assert!(
        legacy_only
            .iter()
            .all(|instance| instance.compat_epoch == 0)
    );

    let _tui_guard =
        LiveGuard::register_tui(temp_home.path(), WorkspaceId::new(), "brain").unwrap();
    let _server_guard = LiveGuard::register_server(temp_home.path()).unwrap();

    let deduped = scan_live_instances(temp_home.path()).unwrap();
    assert_eq!(deduped.len(), 2);
    assert!(
        deduped
            .iter()
            .all(|instance| instance.compat_epoch == RUNTIME_COMPAT_EPOCH)
    );
}

#[test]
fn a_live_lock_reads_as_held_until_its_tui_ends() {
    let home = tempfile::tempdir().unwrap();
    let guard = LiveGuard::register_tui(home.path(), WorkspaceId::new(), "brain").unwrap();
    let name = guard.lock_name().to_owned();
    assert_eq!(lock_held(home.path(), &name), Some(true));
    // A killed TUI leaves its file behind without the lock.
    let left_behind = live_dir(home.path()).join("tui-1-left.lock");
    fs::write(&left_behind, "{}").unwrap();
    assert_eq!(lock_held(home.path(), "tui-1-left.lock"), Some(false));
    drop(guard);
    assert_eq!(lock_held(home.path(), &name), Some(false));
}

#[test]
fn a_live_lock_that_cannot_be_checked_is_not_called_free() {
    let home = tempfile::tempdir().unwrap();
    let live = prepare_live_dir(home.path()).unwrap();
    std::os::unix::fs::symlink("/etc/hosts", live.join("tui-1-link.lock")).unwrap();
    fs::create_dir(live.join("tui-1-dir.lock")).unwrap();
    assert_eq!(lock_held(home.path(), "tui-1-link.lock"), None);
    assert_eq!(lock_held(home.path(), "tui-1-dir.lock"), None);
    assert_eq!(lock_held(home.path(), ".."), None);
    assert_eq!(lock_held(home.path(), "../escape.lock"), None);
}
