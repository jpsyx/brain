//! Offline release-suite verification of the M2 case generator, validator,
//! and mutation controls.

use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn m2_offline_evidence_and_mutation_suite_passes() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new("python3")
        .args([
            "-B",
            "-m",
            "unittest",
            "discover",
            "-s",
            "tests/fixtures/m1",
            "-p",
            "test_m2_*.py",
        ])
        .current_dir(repo_root)
        .stdin(Stdio::null())
        .output()
        .expect("run M2 offline unittest suite");

    assert!(
        output.status.success(),
        "M2 unittest suite failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
