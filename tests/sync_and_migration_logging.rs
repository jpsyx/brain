//! Task 6 of the bulletproof-logging plan: sync (v2 and legacy v1),
//! startup and workspace migrations, bootstrap, skills, and the installer
//! record what they do in the run log, without ever logging a secret and
//! without giving read-only probes side effects.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn source(relative: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(relative))
        .unwrap_or_else(|error| panic!("read {relative}: {error}"))
}

fn assert_logs(relative: &str, needles: &[&str]) {
    let text = source(relative);
    for needle in needles {
        assert!(text.contains(needle), "{relative} must contain {needle:?}");
    }
}

// ---------------------------------------------------------------- installer

fn executable(path: &Path, contents: &str) {
    std::fs::write(path, contents).expect("write executable");
    let mut permissions = std::fs::metadata(path)
        .expect("executable metadata")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).expect("executable permissions");
}

struct InstallFixture {
    _temporary: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
    tools: PathBuf,
    home: PathBuf,
    log: PathBuf,
}

impl InstallFixture {
    fn new() -> Self {
        let temporary = tempfile::tempdir().expect("temporary root");
        let root = temporary.path().join("source");
        let bin = temporary.path().join("bin");
        let tools = temporary.path().join("tools");
        let home = temporary.path().join("home");
        let log = temporary.path().join("migrations.log");
        std::fs::create_dir_all(root.join("target/release")).expect("release directory");
        std::fs::create_dir_all(&bin).expect("bin directory");
        std::fs::create_dir_all(&tools).expect("tools directory");
        std::fs::create_dir_all(&home).expect("home directory");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh"),
            root.join("install.sh"),
        )
        .expect("copy installer");
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"brain\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let script = |who: &str, version: &str| {
            format!(
                "#!/bin/sh\nif [ \"${{1:-}}\" = --version ]; then echo 'brain {version}'; exit 0; fi\necho \"{who} $*\" >> \"$MIGRATION_LOG\"\n"
            )
        };
        executable(&root.join("target/release/brain"), &script("target", "0.71.0"));
        executable(&bin.join("brain"), &script("installed", "0.70.0"));
        executable(&tools.join("cargo"), "#!/bin/sh\nexit 0\n");
        Self {
            _temporary: temporary,
            root,
            bin,
            tools,
            home,
            log,
        }
    }

    fn run_args(&self, args: &[&str]) -> Output {
        let path = format!(
            "{}:{}",
            self.tools.display(),
            std::env::var("PATH").expect("PATH")
        );
        Command::new("bash")
            .arg(self.root.join("install.sh"))
            .args(args)
            .env("BIN_DIR", &self.bin)
            .env("HOME", &self.home)
            .env("MIGRATION_LOG", &self.log)
            .env("PATH", path)
            .output()
            .expect("run installer")
    }

    fn installer_logs(&self) -> Vec<PathBuf> {
        let dir = self.home.join(".cache/brain/logs");
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension().is_some_and(|ext| ext == "log")
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.contains("__install__global__p"))
            })
            .collect()
    }
}

#[test]
fn a_real_install_writes_an_owner_only_installer_log() {
    let fixture = InstallFixture::new();
    let output = fixture.run_args(&[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("installed brain ->"),
        "the stdout contract is unchanged"
    );
    let logs = fixture.installer_logs();
    assert_eq!(logs.len(), 1, "exactly one installer log: {logs:?}");
    let mode = std::fs::metadata(&logs[0]).expect("log metadata").permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "the installer log is owner-only");
    let dir_mode = std::fs::metadata(logs[0].parent().expect("logs dir"))
        .expect("logs dir metadata")
        .permissions()
        .mode();
    assert_eq!(dir_mode & 0o777, 0o700, "the logs directory is owner-only");
    let text = std::fs::read_to_string(&logs[0]).expect("installer log text");
    for needle in ["0.70.0", "0.71.0", "upgrade", "build", "__migrate", "installed"] {
        assert!(text.contains(needle), "installer log records {needle:?}: {text}");
    }
}

#[test]
fn help_and_invalid_arguments_create_no_installer_log() {
    let fixture = InstallFixture::new();
    for args in [&["--help"][..], &["-h"][..], &["--unknown"][..], &["--name"][..]] {
        let output = fixture.run_args(args);
        let _ = output;
        assert!(
            fixture.installer_logs().is_empty(),
            "{args:?} must stay side-effect free"
        );
        assert!(
            !fixture.home.join(".cache").exists(),
            "{args:?} must not even create the logs directory"
        );
    }
}

#[test]
fn run_sh_reports_a_failed_rebuild_and_drops_the_stale_plan_comment() {
    let text = source("run.sh");
    assert!(!text.contains("key=value"), "the plan-protocol comment is stale");
    assert!(!text.contains("just prints the plan"), "the plan-protocol comment is stale");
    assert!(text.contains("rebuild failed"), "a failed rebuild says so on stderr");
}

// ------------------------------------------------------------ brain-sync v2

#[test]
fn brain_sync_has_a_zero_dependency_log_sink() {
    assert_logs(
        "crates/brain-sync/src/log.rs",
        &[
            "pub type LogSink = std::sync::Arc<dyn Fn(&str) + Send + Sync>;",
            "pub fn noop_sink()",
            "pub fn log_line(",
            "RCD_LOG_MAX_BYTES",
            "rotate_if_large",
        ],
    );
    let manifest = source("crates/brain-sync/Cargo.toml");
    assert!(
        !manifest.contains("tracing") && !manifest.contains("\nlog ="),
        "brain-sync gains no logging dependency"
    );
    assert_logs("crates/brain-sync/src/config.rs", &["pub log: LogSink"]);
    assert_logs(
        "crates/brain-sync/src/runner/mod.rs",
        &["pub log: crate::log::LogSink", "noop_sink()"],
    );
}

#[test]
fn v2_runner_publishes_its_active_log_and_wires_the_sink() {
    assert_logs(
        "src/sync/v2/runner.rs",
        &[
            "runner_active_log_path",
            "write_active_pointer",
            "remove_active_pointer",
            "spawn_background_cleanup_if_due",
            "log_sink()",
        ],
    );
    assert_logs(
        "src/sync/v2/mod.rs",
        &["Arc::new(|line| crate::logging::log(line))"],
    );
    assert_logs("src/sync/v2/config.rs", &["log:"]);
    assert_logs("src/sync/v2/watch.rs", &["notify"]);
    assert_logs(
        "src/sync/v2/client.rs",
        &["sync v2 client: stop", "sync v2 client: enqueue"],
    );
}

#[test]
fn tui_sync_engine_logs_swallowed_errors() {
    for relative in [
        "src/tui/sync_engine/app.rs",
        "src/tui/sync_engine/protect.rs",
        "src/tui/sync_engine/receiver.rs",
    ] {
        assert_logs(relative, &["logging::log"]);
    }
    // The polled registry reader logs through the edge-triggered helper so a
    // broken registry cannot flood the log at the 500 ms poll.
    assert_logs("src/tui/sync_engine/source.rs", &["log_polled_error"]);
    assert_logs(
        "src/tui/sync_engine/mod.rs",
        &["log_polled_error", "note_polled_ok", "logging::log"],
    );
}

// -------------------------------------------------------------- legacy v1

#[test]
fn legacy_sync_logs_child_exit_status_and_failures() {
    assert_logs(
        "src/sync/trigger.rs",
        &["background sync child exited pid=", "status="],
    );
    assert_logs("src/sync/lock.rs", &["sync lock:"]);
    assert_logs("src/sync/watch.rs", &["sync watch:"]);
    assert_logs("src/sync/run/mod.rs", &["rclone exited status="]);
    assert_logs(
        "src/sync/csv_sync/transport.rs",
        &["csv sync: download", "csv sync: upload"],
    );
    assert_logs("src/tui/app_sync.rs", &["app sync: reload after sync failed"]);
}

// ------------------------------------------------- migrations and bootstrap

#[test]
fn startup_and_workspace_migrations_log_their_steps() {
    assert_logs(
        "src/startup_migration/mod.rs",
        &["startup migration:", "logging::log"],
    );
    assert_logs("src/migration/coordinator.rs", &["workspace migration:"]);
    assert_logs("src/workspace/bootstrap.rs", &["logging::log"]);
}

#[test]
fn skills_transactions_log_commit_and_rollback() {
    assert_logs("src/skills/install_transaction.rs", &["skills install:"]);
    assert_logs("src/skills/reconcile.rs", &["skills reconcile:"]);
}
