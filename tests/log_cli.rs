use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use brain::logging::index::{
    ActiveSessionPointer, runner_active_log_path, server_active_log_path,
    workspace_active_logs_path, write_active_pointer,
};
use brain::logging::{ProcessRole, SessionLogFile};
use chrono::{DateTime, Local, TimeZone as _};

#[path = "log_cli/fixture.rs"]
mod fixture;
#[path = "log_cli/legacy_help.rs"]
mod legacy_help;
#[path = "log_cli/list_search.rs"]
mod list_search;
#[path = "log_cli/path.rs"]
mod path;
