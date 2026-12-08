use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn executable(path: &Path, contents: &str) {
    std::fs::write(path, contents).expect("write executable");
    let mut permissions = std::fs::metadata(path)
        .expect("executable metadata")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).expect("executable permissions");
}

struct Fixture {
    _temporary: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
    tools: PathBuf,
    log: PathBuf,
    home: PathBuf,
}

impl Fixture {
    fn new(installed_version: Option<&str>, target_version: &str) -> Self {
        let temporary = tempfile::tempdir().expect("temporary root");
        let root = temporary.path().join("source");
        let bin = temporary.path().join("bin");
        let tools = temporary.path().join("tools");
        let log = temporary.path().join("migrations.log");
        let home = temporary.path().join("home");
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
        let target = format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = --version ]; then echo 'brain {target_version}'; exit 0; fi\necho \"target $*\" >> \"$MIGRATION_LOG\"\n"
        );
        executable(&root.join("target/release/brain"), &target);
        if let Some(version) = installed_version {
            let installed = format!(
                "#!/bin/sh\nif [ \"${{1:-}}\" = --version ]; then echo 'brain {version}'; exit 0; fi\necho \"installed $*\" >> \"$MIGRATION_LOG\"\n"
            );
            executable(&bin.join("brain"), &installed);
        }
        executable(&tools.join("cargo"), "#!/bin/sh\nexit 0\n");
        Self {
            _temporary: temporary,
            root,
            bin,
            tools,
            log,
            home,
        }
    }

    fn run(&self) -> Output {
        self.run_args(&[])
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
            .env("MIGRATION_LOG", &self.log)
            .env("HOME", &self.home)
            .env("PATH", path)
            .output()
            .expect("run installer")
    }

    fn migration_log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }
}

#[test]
fn upgrade_runs_migrations_with_the_new_binary_before_replacement() {
    let fixture = Fixture::new(Some("0.70.0"), "0.71.0");

    let output = fixture.run();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture.migration_log(),
        "target __migrate --from-version 0.70.0 --to-version 0.71.0\n"
    );
}

#[test]
fn failed_upgrade_migration_preserves_the_installed_executable() {
    let fixture = Fixture::new(Some("0.70.0"), "0.71.0");
    let installed = fixture.bin.join("brain");
    let before = std::fs::read(&installed).unwrap();
    executable(
        &fixture.root.join("target/release/brain"),
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'brain 0.71.0'; exit 0; fi\nexit 42\n",
    );
    let result = fixture.run();
    assert!(!result.status.success());
    assert_eq!(std::fs::read(installed).unwrap(), before);
}

#[test]
fn downgrade_runs_migrations_with_the_installed_binary_before_replacement() {
    let fixture = Fixture::new(Some("0.72.0"), "0.71.0");

    let output = fixture.run();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture.migration_log(),
        "installed __migrate --from-version 0.72.0 --to-version 0.71.0\n"
    );
}

#[test]
fn same_version_install_reconciles_with_the_replaced_binary() {
    let fixture = Fixture::new(Some("0.71.0"), "0.71.0");

    let output = fixture.run();

    assert!(output.status.success());
    assert_eq!(
        fixture.migration_log(),
        "target __migrate --from-version 0.71.0 --to-version 0.71.0\n"
    );
}

#[test]
fn fresh_install_reconciles_the_target_version() {
    let fixture = Fixture::new(None, "0.71.0");

    let output = fixture.run();

    assert!(output.status.success());
    assert_eq!(
        fixture.migration_log(),
        "target __migrate --from-version 0.71.0 --to-version 0.71.0\n"
    );
}

#[test]
fn workspace_manifest_with_brain_package_installs() {
    let fixture = Fixture::new(None, "0.71.0");
    std::fs::write(
        fixture.root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/x\"]\n\n[package]\nname = \"brain\"\nversion = \"0.1.0\"\n",
    )
    .expect("workspace manifest");

    let output = fixture.run();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(fixture.bin.join("brain").is_file());
    assert_eq!(
        fixture.migration_log(),
        "target __migrate --from-version 0.71.0 --to-version 0.71.0\n"
    );
}

#[test]
fn installer_declares_the_python_runtime_prerequisite() {
    let installer =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh"))
            .expect("installer source");

    assert!(installer.contains("command -v python3"));
    assert!(installer.contains("'python3' not found"));
}

#[test]
fn named_install_migrates_and_replaces_only_the_requested_binary() {
    for (installed, expected) in [
        (
            "0.70.0",
            "target __migrate --from-version 0.70.0 --to-version 0.71.0\n",
        ),
        (
            "0.72.0",
            "installed __migrate --from-version 0.72.0 --to-version 0.71.0\n",
        ),
    ] {
        let fixture = Fixture::new(Some(installed), "0.71.0");
        std::fs::rename(
            fixture.bin.join("brain"),
            fixture.bin.join("contract-probe"),
        )
        .expect("rename installed command");
        let output = fixture.run_args(&["--name", "contract-probe"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(fixture.migration_log(), expected);
        assert_eq!(std::fs::read_dir(&fixture.bin).unwrap().count(), 1);
        assert!(fixture.bin.join("contract-probe").is_file());
        let output = fixture.run_args(&["--name", "contract-probe"]);
        assert!(output.status.success());
        assert!(
            fixture
                .migration_log()
                .ends_with("target __migrate --from-version 0.71.0 --to-version 0.71.0\n")
        );
        assert_eq!(std::fs::read_dir(&fixture.bin).unwrap().count(), 1);
    }
}

#[test]
fn help_and_invalid_arguments_leave_installation_untouched() {
    let fixture = Fixture::new(None, "0.71.0");
    for (args, success) in [
        (vec!["--help"], true),
        (vec!["-h"], true),
        (vec!["--name", "custom", "--help"], true),
        (vec!["--unknown"], false),
        (vec!["--name"], false),
        (vec!["--name", "../escape"], false),
        (vec!["--name", ""], false),
    ] {
        let output = Command::new("/bin/bash")
            .arg(fixture.root.join("install.sh"))
            .args(args)
            .env("BIN_DIR", fixture.bin.join("absent"))
            .env("PATH", "")
            .output()
            .expect("run installer without tools");
        assert_eq!(output.status.success(), success);
        let usage = if success {
            &output.stdout
        } else {
            &output.stderr
        };
        assert!(String::from_utf8_lossy(usage).contains("Usage:"));
        assert_eq!(std::fs::read_dir(&fixture.bin).unwrap().count(), 0);
        assert!(fixture.migration_log().is_empty());
    }
}

#[test]
fn downgrade_retains_helper_for_complete_target_refresh() {
    let fixture = Fixture::new(Some("0.102.25"), "0.101.0");
    let output = fixture.run();
    assert!(output.status.success());
    let log = fixture.migration_log();
    assert!(
        log.contains("installed __refresh-workspace-skills"),
        "{log}"
    );
    assert!(log.contains("--phase preflight"), "{log}");
    assert!(log.contains("--phase apply"), "{log}");
    assert!(log.contains("--installer-refresh-protocol 1"), "{log}");
}

#[path = "install_script/refresh.rs"]
mod refresh;

#[test]
fn stage_permission_failure_cleans_private_stage_before_exit() {
    let fixture = Fixture::new(Some("0.71.0"), "0.71.0");
    let before = std::fs::read(fixture.bin.join("brain")).unwrap();
    executable(&fixture.tools.join("chmod"), "#!/bin/sh\nexit 73\n");
    let output = fixture.run();
    assert_eq!(output.status.code(), Some(73));
    assert_eq!(std::fs::read_dir(&fixture.bin).unwrap().count(), 1);
    assert_eq!(std::fs::read(fixture.bin.join("brain")).unwrap(), before);
    assert!(fixture.migration_log().is_empty());
}

#[test]
fn active_tui_and_server_locks_fail_fast_before_running_cargo_build() {
    for mode in ["tui", "server"] {
        let fixture = Fixture::new(Some("0.71.0"), "0.72.0");
        let cargo_ran = fixture.root.join("cargo-ran");
        executable(
            &fixture.tools.join("cargo"),
            &format!("#!/bin/sh\ntouch '{}'\nexit 0\n", cargo_ran.display()),
        );
        let live_pid = std::process::id();
        if mode == "tui" {
            let ws_cache = fixture.home.join(".cache/brain/workspaces/ws-live");
            std::fs::create_dir_all(&ws_cache).unwrap();
            std::fs::write(ws_cache.join("tui.lock"), format!("{live_pid}\n")).unwrap();
        } else {
            let server_dir = fixture.home.join(".cache/brain/server");
            std::fs::create_dir_all(&server_dir).unwrap();
            std::fs::write(
                server_dir.join("process.json"),
                format!(r#"{{"pid":{live_pid},"port":8787}}"#),
            )
            .unwrap();
        }

        let output = fixture.run();

        assert!(
            !output.status.success(),
            "mode={mode} should refuse install while Brain is active"
        );
        assert!(
            !cargo_ran.exists(),
            "mode={mode} must fail before compiling with cargo"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("close Brain TUIs") && stderr.contains(&live_pid.to_string()),
            "mode={mode} stderr={stderr}"
        );
    }
}

#[test]
fn stale_tui_and_server_locks_do_not_block_install() {
    let fixture = Fixture::new(Some("0.71.0"), "0.72.0");
    let dead_child = Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .stdin(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let dead_pid = dead_child.id();
    let _ = dead_child.wait_with_output().unwrap();

    let ws_cache = fixture.home.join(".cache/brain/workspaces/ws-stale");
    std::fs::create_dir_all(&ws_cache).unwrap();
    std::fs::write(ws_cache.join("tui.lock"), format!("{dead_pid}\n")).unwrap();
    let server_dir = fixture.home.join(".cache/brain/server");
    std::fs::create_dir_all(&server_dir).unwrap();
    std::fs::write(
        server_dir.join("process.json"),
        format!(r#"{{"pid":{dead_pid},"port":8787}}"#),
    )
    .unwrap();

    let output = fixture.run();

    assert!(
        output.status.success(),
        "stale locks must not block install: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
