//! Repository fake-binary wrapper helper for integration tests.

use std::{
    fs,
    path::{Path, PathBuf},
};

#[path = "compiled_fixture_wrap.rs"]
mod wrap;
#[allow(unused_imports)]
pub use wrap::wrap_script;

fn target_tmp_dir() -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|value| !value.is_empty())
        .map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("target"),
            PathBuf::from,
        );
    base.join("tmp")
}

pub fn repo_fake_bin(rel_script: &str, bin_name: &str) -> PathBuf {
    let cache_dir = target_tmp_dir().join("fake-bins");
    fs::create_dir_all(&cache_dir).expect("create fake-bins dir");
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel_script);
    wrap::wrap_script(&cache_dir, bin_name, &script, &[])
}
