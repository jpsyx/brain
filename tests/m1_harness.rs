//! Offline release-suite verification of the M1 Python fixture & evidence harness.
//! Runs with null stdin and zero network or installed frontend dependencies.

use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn m1_offline_fixture_unittest_suite_passes() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new("python3")
        .args(["-B", "-m", "unittest", "discover", "-s", "tests/fixtures/m1"])
        .current_dir(repo_root)
        .stdin(Stdio::null())
        .output()
        .expect("run M1 offline unittest suite");

    assert!(
        output.status.success(),
        "M1 unittest suite failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
