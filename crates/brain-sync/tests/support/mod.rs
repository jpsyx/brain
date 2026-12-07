//! Fixtures shared by the engine's integration tests. Each test file uses a
//! different part of them.
#![allow(dead_code)]

pub mod b2;
pub mod b2_measure;
pub mod contract;
pub mod example;
pub mod forge;
pub mod genesis;
pub mod history;
pub mod join;
pub mod lagging;
pub mod long_log;
pub mod measure;
pub mod recording;
pub mod replica;
pub mod runner;
pub mod scale;
pub mod scenarios;
pub mod slots;
pub mod streams;
pub mod tables;
pub mod wrapped;

use std::fs;
use std::path::Path;

use brain_sync::remote::daemon::{DaemonSpec, RcloneDaemon, find_rclone};

/// Reads the nonproduction B2 credentials from `.env` (plan unit M1.8).
#[allow(unused_imports)]
pub use b2::b2_env;

/// An rclone daemon whose remote is the local directory `remote_dir`, or
/// `None` with a skip line when `rclone` is not on `PATH`.
pub fn local_daemon(remote_dir: &Path, state_dir: &Path) -> Option<RcloneDaemon> {
    fs::create_dir_all(remote_dir).expect("create the remote directory");
    let fs = remote_dir.to_str().expect("a UTF-8 remote directory");
    daemon_on(fs, state_dir)
}

/// Like `local_daemon`, with cloning off so a copy to the remote really
/// moves bytes (the scale harness, plan unit M2.8).
pub fn local_copying_daemon(remote_dir: &Path, state_dir: &Path) -> Option<RcloneDaemon> {
    daemon_on(&scale::copying(remote_dir), state_dir)
}

fn daemon_on(fs: &str, state_dir: &Path) -> Option<RcloneDaemon> {
    let Some(rclone) = find_rclone() else {
        eprintln!("skipping: rclone not on PATH");
        return None;
    };
    let spec = DaemonSpec {
        rclone,
        env: Vec::new(),
        fs: fs.to_owned(),
        legacy_fs: None,
        state_dir: state_dir.to_path_buf(),
        log: brain_sync::log::noop_sink(),
    };
    Some(RcloneDaemon::start(spec).expect("start the rclone daemon"))
}

/// An rclone daemon on a crypt remote over the local directory `remote_dir`,
/// or `None` with a skip line when `rclone` is not on `PATH`.
pub fn local_crypt_daemon(remote_dir: &Path, state_dir: &Path) -> Option<RcloneDaemon> {
    let Some(rclone) = find_rclone() else {
        eprintln!("skipping: rclone not on PATH");
        return None;
    };
    fs::create_dir_all(remote_dir).expect("create the remote directory");
    let password = b2::obscure(&rclone, "a local test password");
    let env = [
        ("RCLONE_CONFIG_LOCALCRYPT_TYPE", "crypt".to_owned()),
        (
            "RCLONE_CONFIG_LOCALCRYPT_REMOTE",
            remote_dir.to_str().expect("a UTF-8 directory").to_owned(),
        ),
        ("RCLONE_CONFIG_LOCALCRYPT_PASSWORD", password),
    ];
    let spec = DaemonSpec {
        rclone,
        env: env
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
        fs: "LOCALCRYPT:brain-sync-v2".to_owned(),
        legacy_fs: Some("LOCALCRYPT:".to_owned()),
        state_dir: state_dir.to_path_buf(),
        log: brain_sync::log::noop_sink(),
    };
    Some(RcloneDaemon::start(spec).expect("start the rclone daemon"))
}
