use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use brain::logging::index::{
    ActiveSessionPointer, discover_logs, matches_query, read_live_active_pointer,
    remove_active_pointer, runner_active_log_path, server_active_log_path,
    workspace_active_logs_path, write_active_pointer,
};
use brain::logging::naming::{build_log_filename, parse_log_filename, sanitize_workspace_slug};
use brain::logging::retention::{rotate_server_log_if_large, run_cleanup, run_cleanup_if_due};
use brain::logging::writer::Logger;
use brain::logging::{
    LogInitConfig, ProcessRole, SessionLogFile, bind_workspace, daily_hook_log_path,
    format_error_chain, init_with, log, logs_dir_from_home, path as current_log_path,
    session_files,
};
use chrono::{DateTime, Local, NaiveDate, TimeZone as _};

fn at(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(year, month, day, hour, min, sec)
        .single()
        .expect("unambiguous local time")
}

fn touch_old(path: &Path, stamp: &str) {
    let status = Command::new("touch")
        .args(["-t", stamp])
        .arg(path)
        .status()
        .expect("touch");
    assert!(status.success(), "touch {stamp} {}", path.display());
}

#[path = "logging_core/index.rs"]
mod index;
#[path = "logging_core/naming.rs"]
mod naming;
#[path = "logging_core/process.rs"]
mod process;
#[path = "logging_core/retention.rs"]
mod retention;
#[path = "logging_core/writer.rs"]
mod writer;
