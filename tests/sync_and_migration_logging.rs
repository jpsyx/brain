//! Sync (v2 and legacy v1),
//! startup and workspace migrations, bootstrap, skills, and the installer
//! record what they do in the run log, without ever logging a secret and
//! without giving read-only probes side effects.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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
        executable(
            &root.join("target/release/brain"),
            &script("target", "0.71.0"),
        );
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
    let mode = std::fs::metadata(&logs[0])
        .expect("log metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "the installer log is owner-only");
    let dir_mode = std::fs::metadata(logs[0].parent().expect("logs dir"))
        .expect("logs dir metadata")
        .permissions()
        .mode();
    assert_eq!(dir_mode & 0o777, 0o700, "the logs directory is owner-only");
    let text = std::fs::read_to_string(&logs[0]).expect("installer log text");
    for needle in [
        "0.70.0",
        "0.71.0",
        "upgrade",
        "build",
        "__migrate",
        "installed",
    ] {
        assert!(
            text.contains(needle),
            "installer log records {needle:?}: {text}"
        );
    }
}

#[test]
fn help_and_invalid_arguments_create_no_installer_log() {
    let fixture = InstallFixture::new();
    for args in [
        &["--help"][..],
        &["-h"][..],
        &["--unknown"][..],
        &["--name"][..],
    ] {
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

// ------------------------------------------------------------------- run.sh

#[test]
fn run_sh_reports_a_failed_rebuild_with_its_exit_status() {
    let temporary = tempfile::tempdir().expect("temporary root");
    let root = temporary.path().join("source");
    let tools = temporary.path().join("tools");
    std::fs::create_dir_all(root.join("src")).expect("src directory");
    std::fs::create_dir_all(root.join("crates")).expect("crates directory");
    std::fs::create_dir_all(root.join("target/release")).expect("release directory");
    std::fs::create_dir_all(&tools).expect("tools directory");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("run.sh"),
        root.join("run.sh"),
    )
    .expect("copy run.sh");
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"brain\"\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "// newer than the binary\n").unwrap();
    executable(
        &root.join("target/release/brain"),
        "#!/bin/sh\necho stale-binary\n",
    );
    executable(
        &tools.join("cargo"),
        "#!/bin/sh\necho fake build error >&2\nexit 42\n",
    );
    let status = Command::new("touch")
        .args(["-t", "202001010000"])
        .arg(root.join("target/release/brain"))
        .status()
        .expect("backdate the stale binary");
    assert!(status.success());
    let output = Command::new("bash")
        .arg(root.join("run.sh"))
        .arg("--version")
        .env(
            "PATH",
            format!(
                "{}:{}",
                tools.display(),
                std::env::var("PATH").expect("PATH")
            ),
        )
        .output()
        .expect("run run.sh against the failing cargo");
    assert_eq!(output.status.code(), Some(42), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("rebuild failed"), "{stderr}");
    assert!(
        stderr.contains("42"),
        "the exit status is reported: {stderr}"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("stale-binary"),
        "the stale binary never ran"
    );
}

// ------------------------------------------------------------ brain-sync v2

#[test]
fn brain_sync_sink_delivers_lines_and_rotates_oversized_daemon_logs() {
    use std::sync::{Arc, Mutex};

    let lines = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&lines);
    let sink: brain_sync::log::LogSink = Arc::new(move |line: &str| {
        captured.lock().expect("lines").push(line.to_owned());
    });
    brain_sync::log::log_line(&sink, "engine phase=scan");
    brain_sync::log::log_line(&brain_sync::log::noop_sink(), "dropped");
    brain_sync::log::log_line(&sink, "engine phase=apply");
    assert_eq!(
        lines.lock().expect("lines").as_slice(),
        ["engine phase=scan", "engine phase=apply"]
    );

    let temporary = tempfile::tempdir().expect("temporary root");
    let daemon_log = temporary.path().join("rcd.log");
    std::fs::write(&daemon_log, "small\n").unwrap();
    assert!(
        !brain_sync::log::rotate_if_large(&daemon_log, brain_sync::log::RCD_LOG_MAX_BYTES).unwrap(),
        "a small daemon log stays put"
    );
    std::fs::write(&daemon_log, "x".repeat(64)).unwrap();
    assert!(
        brain_sync::log::rotate_if_large(&daemon_log, 16).unwrap(),
        "an oversized daemon log rotates"
    );
    assert!(!daemon_log.exists());
    assert_eq!(
        std::fs::read_to_string(temporary.path().join("rcd.log.prev")).unwrap(),
        "x".repeat(64)
    );
    assert!(
        !brain_sync::log::rotate_if_large(&daemon_log, 16).unwrap(),
        "a missing daemon log is not an error"
    );
}

#[test]
fn v2_sink_and_legacy_sync_lock_write_through_the_run_log() {
    let temporary = tempfile::tempdir().expect("temporary root");
    let logs_dir = temporary.path().join("logs");
    let _guard = brain::logging::init_with(brain::logging::LogInitConfig {
        role: brain::logging::ProcessRole::Cli,
        workspace: Some("brain".to_owned()),
        verbose: false,
        stdout: false,
        logs_dir: Some(logs_dir),
        max_file_bytes: Some(64 * 1024),
    })
    .expect("install the run logger");

    let sink = brain::sync::v2::log_sink();
    sink("sync v2 behavioral probe line");

    let lock_path = temporary.path().join("state/sync.lock");
    let held = brain::sync::lock::try_acquire(&lock_path);
    assert!(held.is_some(), "the first acquisition wins the lock");
    assert!(
        brain::sync::lock::try_acquire(&lock_path).is_none(),
        "a held legacy sync lock refuses a second owner"
    );
    drop(held);

    let log_path = brain::logging::path().expect("run log path");
    let text = std::fs::read_to_string(&log_path).expect("run log text");
    assert!(text.contains("sync v2 behavioral probe line"), "{text}");
    assert!(text.contains("sync lock: acquired"), "{text}");
}

// ------------------------------------------------- migrations and bootstrap

fn run_brain_in(home: &Path, config: &Path, args: &[&str]) -> (u32, Output) {
    let child = Command::new(env!("CARGO_BIN_EXE_brain"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", config)
        .env("NO_COLOR", "1")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn brain");
    let pid = child.id();
    let output = child.wait_with_output().expect("brain output");
    (pid, output)
}

#[test]
fn startup_migration_steps_are_recorded_in_the_run_log() {
    let temporary = tempfile::tempdir().expect("temporary root");
    let home = temporary.path().join("home");
    let config = temporary.path().join("config");
    let (_, repair) = run_brain_in(
        &home,
        &config,
        &[
            "workspace",
            "repair",
            "--manifest",
            "--local-user-id",
            "test-user",
        ],
    );
    assert!(
        repair.status.success(),
        "{}",
        String::from_utf8_lossy(&repair.stderr)
    );
    let (pid, output) = run_brain_in(
        &home,
        &config,
        &["-w", "no-such-workspace", "config", "get", "missing"],
    );
    assert!(!output.status.success(), "{output:?}");
    let marker = format!("__p{pid}");
    let log_path = std::fs::read_dir(home.join(".cache/brain/logs"))
        .expect("logs directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().contains(&marker))
        })
        .expect("run log for the migrated invocation");
    let text = std::fs::read_to_string(&log_path).expect("run log text");
    assert!(
        text.contains("startup migration:"),
        "the startup migration recorded its steps: {text}"
    );
}
