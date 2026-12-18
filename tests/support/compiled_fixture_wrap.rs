//! Script-wrapping compiled native fixture helper for integration tests.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

#[path = "compiled_fixture_core.rs"]
mod core;

pub fn wrap_script(dir: &Path, name: &str, script: &Path, env: &[(&str, &str)]) -> PathBuf {
    let mut cfg = format!("EXEC_TARGET={}\n", script.display());
    for (key, value) in env {
        let _ = writeln!(cfg, "ENV:{key}={value}");
    }
    core::install_fixture(dir, name, &cfg)
}
