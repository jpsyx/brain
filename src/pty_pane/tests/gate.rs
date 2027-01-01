//! Holds a test child until the test opens its gate.

use std::path::Path;

/// `command`, held until the file at `open` exists.
pub(super) fn gated(open: &Path, command: &str) -> String {
    format!(
        "until [ -e {} ]; do sleep 0.01; done; {command}",
        crate::agent::frontend::shell_quote(&open.display().to_string())
    )
}

#[test]
fn the_gate_reads_a_directory_name_with_spaces_or_a_quote() {
    let root = tempfile::tempdir().expect("a directory");
    for name in ["temp", "with spaces", "Sam's Temp"] {
        let directory = root.path().join(name);
        std::fs::create_dir(&directory).expect("the directory");
        let open = directory.join("open");
        std::fs::write(&open, "").expect("open the gate");

        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &gated(&open, "printf ran")])
            .output()
            .expect("run the shell");

        assert_eq!(String::from_utf8_lossy(&output.stdout), "ran", "{name}");
    }
}
