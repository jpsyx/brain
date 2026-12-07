//! Headless `brain` command builders for integration tests.
//!
//! A spawned `brain` that inherits stdin sees a TTY whenever tests run in an
//! interactive terminal and can block on `/dev/tty` prompts such as
//! missing-persona onboarding. Every builder here detaches stdin with
//! `Stdio::null()`.

use std::path::Path;
use std::process::{Command, Stdio};

#[allow(dead_code)]
#[must_use]
pub fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_brain"));
    command.stdin(Stdio::null());
    command
}

#[allow(dead_code)]
#[must_use]
pub fn isolated(home: &Path, config_home: &Path) -> Command {
    let mut command = command();
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", config_home)
        .env("NO_COLOR", "1");
    command
}
