use std::process::Command;

fn brain(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_brain"))
        .args(args)
        .output()
        .expect("run brain binary");
    assert!(
        output.status.success(),
        "brain {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("version output is utf-8")
}

#[test]
fn version_surfaces_match_the_crate_version() {
    let expected = concat!("brain ", env!("CARGO_PKG_VERSION"), "\n");
    assert_eq!(brain(&["--version"]), expected);
    assert_eq!(brain(&["-v"]), expected);
    assert_eq!(brain(&["version"]), expected);
}

/// The live matrices tell the two builds apart by this marker, and refuse a
/// shipped binary that carries it.
#[test]
fn only_a_test_lease_build_carries_the_marker() {
    let binary = std::fs::read(env!("CARGO_BIN_EXE_brain")).unwrap();
    let marker = b"brain-build: test-leases";
    let marked = binary.windows(marker.len()).any(|bytes| bytes == marker);
    assert_eq!(marked, cfg!(feature = "test-leases"));
}
