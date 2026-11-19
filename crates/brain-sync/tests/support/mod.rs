//! Fixtures shared by the engine's integration tests. Each test file uses a
//! different part of them.
#![allow(dead_code)]

pub mod contract;
pub mod recording;
pub mod replica;
pub mod scenarios;

use std::fs;
use std::path::Path;

use brain_sync::remote::daemon::{DaemonSpec, RcloneDaemon, find_rclone};

/// An rclone daemon whose remote is the local directory `remote_dir`, or
/// `None` with a skip line when `rclone` is not on `PATH`.
pub fn local_daemon(remote_dir: &Path, state_dir: &Path) -> Option<RcloneDaemon> {
    let Some(rclone) = find_rclone() else {
        eprintln!("skipping: rclone not on PATH");
        return None;
    };
    fs::create_dir_all(remote_dir).expect("create the remote directory");
    let spec = DaemonSpec {
        rclone,
        env: Vec::new(),
        fs: remote_dir
            .to_str()
            .expect("a UTF-8 remote directory")
            .to_owned(),
        legacy_fs: None,
        state_dir: state_dir.to_path_buf(),
    };
    Some(RcloneDaemon::start(spec).expect("start the rclone daemon"))
}
