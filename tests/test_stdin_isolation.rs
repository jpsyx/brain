//! Structural guard: spawned `brain` processes in tests must never inherit stdin.
//!
//! When tests run in an interactive terminal, a child `brain` that inherits
//! stdin sees `stdin().is_terminal() == true` and may block forever on an
//! interactive `/dev/tty` prompt (for example missing-persona onboarding).
//! `Command::output()` defaults stdin to null, while `.spawn()`, `.status()`,
//! and reusable `Command` builders must configure `.stdin(...)` explicitly
//! without `Stdio::inherit()`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[path = "test_stdin_isolation/audit.rs"]
mod audit;
#[path = "test_stdin_isolation/syntax.rs"]
mod syntax;

#[test]
fn test_spawns_of_brain_never_inherit_stdin() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let test_roots = [
        manifest_dir.join("tests"),
        manifest_dir.join("crates/brain-sync/tests"),
    ];
    let files = collect_rust_files(&test_roots);
    let const_aliases = syntax::collect_brain_const_aliases(&files);

    let mut violations = Vec::new();
    for (path, source) in &files {
        if !source.contains("Command::new") && !source.contains(".stdin(") {
            continue;
        }
        let label = path
            .strip_prefix(manifest_dir)
            .unwrap_or(path)
            .display()
            .to_string();
        violations.extend(audit::audit_source(&label, source, &const_aliases));
    }

    assert!(
        violations.is_empty(),
        "test `brain` commands must configure non-inherited stdin (e.g. `.stdin(Stdio::null())`):\n{}",
        violations.join("\n")
    );
}

#[test]
fn guard_rejects_inherited_stdin_and_accepts_isolated_spawns() {
    let aliases = BTreeSet::from(["BRAIN".to_owned()]);

    for (name, snippet) in [
        (
            "spawn without stdin",
            r#"fn f() { let _ = Command::new(env!("CARGO_BIN_EXE_brain")).args(["tasks"]).spawn().unwrap(); }"#,
        ),
        (
            "status without stdin",
            r#"fn f() { let _ = Command::new(env!("CARGO_BIN_EXE_brain")).arg("tasks").status().unwrap(); }"#,
        ),
        (
            "const alias spawn without stdin",
            "fn f() { let _ = Command::new(BRAIN).spawn().unwrap(); }",
        ),
        (
            "reusable builder without stdin",
            r#"fn f() -> Command { let mut c = Command::new(env!("CARGO_BIN_EXE_brain")); c.env("NO_COLOR", "1"); c }"#,
        ),
        (
            "shell barrier without stdin",
            r#"fn f() -> Command { let mut c = Command::new("sh"); c.arg("-c").arg("exec \"$@\"").arg(env!("CARGO_BIN_EXE_brain")); c }"#,
        ),
        (
            "explicit Stdio::inherit on output",
            r#"fn f() { let _ = Command::new(env!("CARGO_BIN_EXE_brain")).stdin(Stdio::inherit()).output().unwrap(); }"#,
        ),
        (
            "conditional stdin before spawn",
            r#"fn f(b: bool) { let mut c = Command::new(env!("CARGO_BIN_EXE_brain")); if b { c.stdin(Stdio::null()); } let _ = c.spawn().unwrap(); }"#,
        ),
    ] {
        let violations = audit::audit_source(name, snippet, &aliases);
        assert!(
            !violations.is_empty(),
            "expected guard to reject `{name}`, got no violations"
        );
    }

    for (name, snippet) in [
        (
            "spawn with Stdio::null",
            r#"fn f() { let _ = Command::new(env!("CARGO_BIN_EXE_brain")).stdin(Stdio::null()).spawn().unwrap(); }"#,
        ),
        (
            "spawn with Stdio::piped",
            r#"fn f() { let _ = Command::new(env!("CARGO_BIN_EXE_brain")).stdin(Stdio::piped()).spawn().unwrap(); }"#,
        ),
        (
            "direct output defaults stdin to null",
            r#"fn f() { let _ = Command::new(env!("CARGO_BIN_EXE_brain")).args(["tasks"]).output().unwrap(); }"#,
        ),
        (
            "local builder consumed only by output",
            r#"fn f() { let mut c = Command::new(env!("CARGO_BIN_EXE_brain")); c.env("NO_COLOR", "1"); let _ = c.output().unwrap(); }"#,
        ),
        (
            "reusable builder with Stdio::null",
            r#"fn f() -> Command { let mut c = Command::new(env!("CARGO_BIN_EXE_brain")); c.stdin(Stdio::null()); c }"#,
        ),
        (
            "pty CommandBuilder uses its own slave tty",
            r#"fn f() { let _ = CommandBuilder::new(env!("CARGO_BIN_EXE_brain")); }"#,
        ),
        (
            "passing binary path to non-command struct does not taint unrelated kill status",
            r#"fn f() { let client = Client::new(PathBuf::from(env!("CARGO_BIN_EXE_brain"))); let record = client.start(); let _ = Command::new("kill").args(["-KILL", &record.pid.to_string()]).status().unwrap(); }"#,
        ),
    ] {
        let violations = audit::audit_source(name, snippet, &aliases);
        assert!(
            violations.is_empty(),
            "expected guard to accept `{name}`, got:\n{}",
            violations.join("\n")
        );
    }
}

fn collect_rust_files(roots: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    for root in roots {
        if !root.exists() {
            continue;
        }
        for entry in walkdir::WalkDir::new(root) {
            let entry = entry.expect("walk source tree");
            let path = entry.path();
            if entry.file_type().is_file()
                && path.extension().and_then(|ext| ext.to_str()) == Some("rs")
            {
                let source = std::fs::read_to_string(path)
                    .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
                files.push((path.to_path_buf(), source));
            }
        }
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}
