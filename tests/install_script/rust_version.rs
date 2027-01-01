use std::path::Path;
use std::process::Output;

use super::{Fixture, executable};

fn manifest(root: &Path, rust_version: Option<&str>) {
    let line = rust_version.map_or_else(String::new, |v| format!("rust-version = \"{v}\"\n"));
    std::fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"brain\"\nversion = \"0.1.0\"\n{line}"),
    )
    .expect("manifest");
}

/// A checkout requiring `required`, a compiler printing `reported`, and a
/// cargo and rustup that record that they ran.
fn fixture(required: &str, reported: &str) -> Fixture {
    let fixture = Fixture::new(Some("0.71.0"), "0.71.0");
    manifest(&fixture.root, Some(required));
    executable(
        &fixture.tools.join("rustc"),
        &format!("#!/bin/sh\necho '{reported}'\n"),
    );
    for tool in ["cargo", "rustup"] {
        executable(
            &fixture.tools.join(tool),
            &format!("#!/bin/sh\ntouch \"$HOME/{tool}-ran\"\n"),
        );
    }
    fixture
}

fn assert_proceeds(fixture: &Fixture, output: &Output, case: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{case}: {stderr}");
    assert!(fixture.home.join("cargo-ran").exists(), "{case}: no build");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.lines().count(), 1, "{case}: {stdout}");
    assert!(
        stdout.starts_with("installed brain -> "),
        "{case}: {stdout}"
    );
}

fn assert_rejected(fixture: &Fixture, output: &Output, detected: &str, required: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains(detected), "{stderr}");
    assert!(stderr.contains(required), "{stderr}");
    assert!(stderr.contains("rustup update"), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(!fixture.home.join("cargo-ran").exists(), "built anyway");
    assert!(!fixture.home.join("rustup-ran").exists(), "ran rustup");
    assert_eq!(fixture.migration_log(), "");
}

#[test]
fn older_compiler_is_rejected_before_build_migration_and_replacement() {
    for (required, reported, detected) in [
        ("1.88", "rustc 1.85.0 (4d91de4e4 2025-02-17)", "1.85.0"),
        ("1.88.1", "rustc 1.88.0 (abc 2025-06-23)", "1.88.0"),
        ("1.88", "rustc 1.87.0-nightly (abc 2025-03-01)", "1.87.0"),
    ] {
        let fixture = fixture(required, reported);
        let installed = fixture.bin.join("brain");
        let before = std::fs::read(&installed).unwrap();

        let output = fixture.run();

        assert_rejected(&fixture, &output, detected, required);
        assert_eq!(std::fs::read(&installed).unwrap(), before);
        assert_eq!(std::fs::read_dir(&fixture.bin).unwrap().count(), 1);
    }
}

#[test]
fn minimum_and_newer_compilers_proceed() {
    for (required, reported) in [
        ("1.88", "rustc 1.88.0 (abc 2025-06-23)"),
        ("1.88.0", "rustc 1.88.0 (abc 2025-06-23) (Homebrew)"),
        ("1.88", "rustc 1.88.0-nightly (abc 2025-04-01)"),
        ("1.88", "rustc 1.100.0 (abc 2026-11-09)"),
        ("1.88", "rustc 2.0.0"),
    ] {
        let fixture = fixture(required, reported);
        let output = fixture.run();
        assert_proceeds(&fixture, &output, reported);
    }
}

#[test]
fn uncertain_comparisons_are_left_to_cargo() {
    for (required, rustc) in [
        ("1.88", "#!/bin/sh\necho 'something else 1.0.0'\n"),
        ("1.88", "#!/bin/sh\necho 'rustc unknown'\n"),
        ("1.88", "#!/bin/sh\necho 'rustc 1.85.0'\nexit 1\n"),
        ("soon", "#!/bin/sh\necho 'rustc 1.85.0'\n"),
    ] {
        let fixture = fixture(required, "unused");
        executable(&fixture.tools.join("rustc"), rustc);
        let output = fixture.run();
        assert_proceeds(&fixture, &output, rustc);
    }
}

/// The selected checkout's compiler and minimum decide, not the installer's.
#[test]
fn target_source_supplies_its_own_minimum_and_compiler() {
    for (required, accepted) in [(Some("1.90"), false), (Some("1.80"), true), (None, true)] {
        let fixture = fixture("1.99", "unused");
        let target = fixture.root.with_file_name("older source");
        std::fs::create_dir_all(target.join("target/release")).unwrap();
        manifest(&target, required);
        // Older than the helper-published generation, so the shell replaces it.
        executable(
            &target.join("target/release/brain"),
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'brain 0.105.0'; fi\n",
        );
        // Like a rustup override, the answer depends on the working directory.
        std::fs::write(target.join("compiler"), "rustc 1.85.0\n").unwrap();
        executable(
            &fixture.tools.join("rustc"),
            "#!/bin/sh\ncat compiler 2>/dev/null || echo 'rustc 1.99.0'\n",
        );

        let output = fixture.run_args(&["--target-source", target.to_str().unwrap()]);

        if accepted {
            assert_proceeds(&fixture, &output, required.unwrap_or("none"));
        } else {
            assert_rejected(&fixture, &output, "1.85.0", "1.90");
        }
    }
}

#[test]
fn rustc_environment_variable_names_the_compiler_to_ask() {
    let fixture = fixture("1.88", "rustc 1.90.0");
    let chosen = fixture.tools.join("chosen-rustc");
    executable(&chosen, "#!/bin/sh\necho 'rustc 1.85.0'\n");

    let output = std::process::Command::new("bash")
        .arg(fixture.root.join("install.sh"))
        .env("BIN_DIR", &fixture.bin)
        .env("HOME", &fixture.home)
        .env("MIGRATION_LOG", &fixture.log)
        .env("RUSTC", &chosen)
        .env(
            "PATH",
            format!(
                "{}:{}",
                fixture.tools.display(),
                std::env::var("PATH").unwrap()
            ),
        )
        .output()
        .expect("run installer");

    assert_rejected(&fixture, &output, "1.85.0", "1.88");
}
