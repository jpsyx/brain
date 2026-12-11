use std::fs;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use brain::startup_migration::compat::RUNTIME_COMPAT_EPOCH;
use brain::startup_migration::live::{LiveGuard, LiveKind, LiveRecord, scan_live_instances};
use brain::startup_migration::pending::{
    InstalledVersion, METADATA_SCHEMA_VERSION, PENDING_MIGRATION_EXIT_CODE, build_pending_record,
    installed_version_path, pending_migration_path, read_installed_version, read_pending_migration,
    write_installed_version, write_pending_migration,
};
use brain::workspace::{WorkspaceId, WorkspaceManifest};
use serde_json::json;
use sha2::{Digest as _, Sha256};

const WS_ID: &str = "11111111-1111-4111-8111-111111111111";

struct LiveFixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    bin_dir: PathBuf,
    stage_dir: PathBuf,
}

impl LiveFixture {
    fn new(recorded_version: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let root = temp.path().join("workspace");
        let bin_dir = temp.path().join("bin");
        let stage_dir = temp.path().join("stage");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&stage_dir).unwrap();

        let id = WorkspaceId::parse(WS_ID).unwrap();
        WorkspaceManifest::new(id).write_new(&root).unwrap();

        let config_dir = home.join(".config/brain");
        fs::create_dir_all(config_dir.join("migrations")).unwrap();
        fs::write(config_dir.join("migrations/version"), recorded_version).unwrap();
        let env_json = json!({
            "schema_version": 4,
            "default_workspace": "alpha",
            "workspaces": {
                "alpha": {
                    "workspace_id": WS_ID,
                    "root": root,
                    "local_user_id": "member",
                    "env": {}
                }
            }
        });
        fs::write(
            config_dir.join("env.json"),
            serde_json::to_vec_pretty(&env_json).unwrap(),
        )
        .unwrap();

        Self {
            _temp: temp,
            home,
            bin_dir,
            stage_dir,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_brain"))
            .args(args)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env_remove("BRAIN_WORKSPACE")
            .env_remove("BRAIN_WORKSPACE_ID")
            .output()
            .unwrap()
    }

    fn stage_current_binary(&self, name: &str) -> (PathBuf, String) {
        let staged = self.stage_dir.join(name);
        let real = env!("CARGO_BIN_EXE_brain").replace('\'', "'\\''");
        fs::write(&staged, format!("#!/bin/sh\nexec '{real}' \"$@\"\n")).unwrap();
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).unwrap();
        let digest = sha256_file(&staged);
        (staged, digest)
    }

    fn write_stub_executable(path: &Path, version: &str) -> String {
        fs::write(
            path,
            format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'brain {version}'; else echo '--workspace -w sync'; fi\n"
            ),
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        sha256_file(path)
    }
}

fn sha256_file(path: &Path) -> String {
    let mut file = fs::File::open(path).unwrap();
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let read = file.read(&mut buf).unwrap();
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    format!("{:x}", hasher.finalize())
}

#[test]
fn same_epoch_refresh_succeeds_while_live_tui_and_server_guards_are_held() {
    let f = LiveFixture::new("0.113.4");
    let installed = f.bin_dir.join("brain");
    let installed_sha = LiveFixture::write_stub_executable(&installed, "0.113.4");
    let (staged, staged_sha) = f.stage_current_binary("target");

    let ws_id = WorkspaceId::parse(WS_ID).unwrap();
    let tui_guard = LiveGuard::register_tui(&f.home, ws_id, "alpha").unwrap();
    let server_guard = LiveGuard::register_server(&f.home).unwrap();

    let version = env!("CARGO_PKG_VERSION");
    for phase in ["prepare", "preflight"] {
        let out = f.run(&[
            "__refresh-workspace-skills",
            "--target-binary",
            staged.to_str().unwrap(),
            "--target-version",
            version,
            "--phase",
            phase,
            "--expected-target-sha256",
            &staged_sha,
            "--from-version",
            "0.113.4",
        ]);
        assert!(
            out.status.success(),
            "phase={phase} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let apply = f.run(&[
        "__refresh-workspace-skills",
        "--target-binary",
        staged.to_str().unwrap(),
        "--target-version",
        version,
        "--phase",
        "apply",
        "--expected-target-sha256",
        &staged_sha,
        "--from-version",
        "0.113.4",
        "--replace-binary",
        installed.to_str().unwrap(),
        "--expected-installed-sha256",
        &installed_sha,
    ]);
    assert!(
        apply.status.success(),
        "apply failed: {}",
        String::from_utf8_lossy(&apply.stderr)
    );

    assert_eq!(sha256_file(&installed), staged_sha);
    assert_eq!(read_pending_migration(&f.home).unwrap(), None);
    let meta = read_installed_version(&f.home)
        .unwrap()
        .expect("installed-version metadata written");
    assert_eq!(meta.version, version);
    assert_eq!(meta.compat_epoch, RUNTIME_COMPAT_EPOCH);
    assert_eq!(meta.binary_sha256, staged_sha);

    // Live guards remained untouched throughout the live upgrade.
    assert_eq!(scan_live_instances(&f.home).unwrap().len(), 2);
    drop(tui_guard);
    drop(server_guard);
}

#[test]
fn pending_breaking_migration_blocks_ordinary_commands_with_exit_75_and_allows_escape_hatches() {
    let f = LiveFixture::new("0.113.4");
    let version = env!("CARGO_PKG_VERSION");
    write_pending_migration(
        &f.home,
        &build_pending_record(
            None,
            "0.113.4",
            version,
            1,
            2,
            &"a".repeat(64),
            "2026-12-09T12:00:00Z",
        ),
    )
    .unwrap();

    let old_tui = LiveGuard::register_at(
        &f.home,
        &LiveRecord {
            schema_version: 1,
            kind: LiveKind::Tui,
            pid: std::process::id(),
            version: "0.113.4".to_owned(),
            compat_epoch: 1,
            workspace_id: Some(WorkspaceId::parse(WS_ID).unwrap()),
            workspace_name: Some("alpha".to_owned()),
        },
    )
    .unwrap();

    for cmd in [&["workspace", "list"][..], &["skills", "sync"][..]] {
        let blocked = f.run(cmd);
        assert_eq!(
            blocked.status.code(),
            Some(PENDING_MIGRATION_EXIT_CODE),
            "cmd={cmd:?} stderr: {}",
            String::from_utf8_lossy(&blocked.stderr)
        );
        let stderr = String::from_utf8_lossy(&blocked.stderr);
        assert!(stderr.contains("Restart brain"), "cmd={cmd:?} {stderr}");
        assert!(stderr.contains("brain killall"), "cmd={cmd:?} {stderr}");
    }

    // Escape hatches bypass the pending-migration gate.
    assert!(f.run(&["--version"]).status.success());
    assert!(f.run(&["server", "status"]).status.success());

    // Dropping the incompatible live guard lets the next command settle cleanly.
    drop(old_tui);
    let settled = f.run(&["workspace", "list"]);
    assert!(
        settled.status.success(),
        "settlement failed: {}",
        String::from_utf8_lossy(&settled.stderr)
    );
    assert_eq!(read_pending_migration(&f.home).unwrap(), None);
    let recorded = fs::read_to_string(f.home.join(".config/brain/migrations/version")).unwrap();
    assert_eq!(recorded.trim(), version);
}

#[test]
fn chained_breaking_refresh_defers_and_preserves_earliest_from_version() {
    let f = LiveFixture::new("0.112.0");
    let installed = f.bin_dir.join("brain");
    let installed_sha = LiveFixture::write_stub_executable(&installed, "0.113.4");
    let (staged, staged_sha) = f.stage_current_binary("target");

    write_pending_migration(
        &f.home,
        &build_pending_record(
            None,
            "0.112.0",
            "0.113.4",
            1,
            2,
            &installed_sha,
            "2026-12-09T10:00:00Z",
        ),
    )
    .unwrap();
    let old_tui = LiveGuard::register_at(
        &f.home,
        &LiveRecord {
            schema_version: 1,
            kind: LiveKind::Tui,
            pid: std::process::id(),
            version: "0.112.0".to_owned(),
            compat_epoch: 1,
            workspace_id: Some(WorkspaceId::parse(WS_ID).unwrap()),
            workspace_name: Some("alpha".to_owned()),
        },
    )
    .unwrap();

    let version = env!("CARGO_PKG_VERSION");
    for phase in ["prepare", "preflight"] {
        let out = f.run(&[
            "__refresh-workspace-skills",
            "--target-binary",
            staged.to_str().unwrap(),
            "--target-version",
            version,
            "--phase",
            phase,
            "--expected-target-sha256",
            &staged_sha,
            "--from-version",
            "0.113.4",
        ]);
        assert!(
            out.status.success(),
            "phase={phase} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let apply = f.run(&[
        "__refresh-workspace-skills",
        "--target-binary",
        staged.to_str().unwrap(),
        "--target-version",
        version,
        "--phase",
        "apply",
        "--expected-target-sha256",
        &staged_sha,
        "--from-version",
        "0.113.4",
        "--replace-binary",
        installed.to_str().unwrap(),
        "--expected-installed-sha256",
        &installed_sha,
    ]);
    assert!(
        apply.status.success(),
        "deferred apply failed: {}",
        String::from_utf8_lossy(&apply.stderr)
    );
    let stderr = String::from_utf8_lossy(&apply.stderr);
    assert!(stderr.contains("breaking migrations deferred"), "{stderr}");
    assert_eq!(sha256_file(&installed), staged_sha);

    // Earliest unmigrated version and pending state are preserved.
    let pending = read_pending_migration(&f.home)
        .unwrap()
        .expect("pending.json preserved");
    assert_eq!(pending.from_version, "0.112.0");
    assert_eq!(pending.to_version, version);
    assert_eq!(pending.required_epoch, 2);
    assert_eq!(
        fs::read_to_string(f.home.join(".config/brain/migrations/version"))
            .unwrap()
            .trim(),
        "0.112.0"
    );

    drop(old_tui);
    let settled = f.run(&["workspace", "list"]);
    assert!(
        settled.status.success(),
        "post-chain settlement failed: {}",
        String::from_utf8_lossy(&settled.stderr)
    );
    assert_eq!(read_pending_migration(&f.home).unwrap(), None);
    assert_eq!(
        fs::read_to_string(f.home.join(".config/brain/migrations/version"))
            .unwrap()
            .trim(),
        version
    );
}

#[test]
fn downgrade_refuses_while_live_tui_guard_or_pending_migration_exists() {
    let f = LiveFixture::new(env!("CARGO_PKG_VERSION"));
    let target = f.stage_dir.join("old-brain");
    let target_sha = LiveFixture::write_stub_executable(&target, "0.101.0");

    // Case A: live TUI guard blocks downgrade.
    let tui_guard =
        LiveGuard::register_tui(&f.home, WorkspaceId::parse(WS_ID).unwrap(), "alpha").unwrap();
    let blocked_live = f.run(&[
        "__refresh-workspace-skills",
        "--target-binary",
        target.to_str().unwrap(),
        "--target-version",
        "0.101.0",
        "--phase",
        "preflight",
        "--expected-target-sha256",
        &target_sha,
        "--from-version",
        env!("CARGO_PKG_VERSION"),
    ]);
    assert!(!blocked_live.status.success());
    drop(tui_guard);

    // Case B: unsettled pending migration blocks downgrade even with no live TUIs.
    write_pending_migration(
        &f.home,
        &build_pending_record(
            None,
            "0.113.4",
            env!("CARGO_PKG_VERSION"),
            1,
            2,
            &"b".repeat(64),
            "2026-12-09T10:00:00Z",
        ),
    )
    .unwrap();
    let blocked_pending = f.run(&[
        "__refresh-workspace-skills",
        "--target-binary",
        target.to_str().unwrap(),
        "--target-version",
        "0.101.0",
        "--phase",
        "preflight",
        "--expected-target-sha256",
        &target_sha,
        "--from-version",
        env!("CARGO_PKG_VERSION"),
    ]);
    assert!(!blocked_pending.status.success());
    assert!(
        String::from_utf8_lossy(&blocked_pending.stderr).contains("pending migrations"),
        "{}",
        String::from_utf8_lossy(&blocked_pending.stderr)
    );
}

#[test]
fn downgrade_migration_cleans_up_live_update_state() {
    let f = LiveFixture::new("0.114.0");
    let live_dir = f.home.join(".cache/brain/live");
    fs::create_dir_all(&live_dir).unwrap();
    write_installed_version(
        &f.home,
        &InstalledVersion {
            schema_version: METADATA_SCHEMA_VERSION,
            version: "0.114.0".to_owned(),
            compat_epoch: 1,
            binary_sha256: "a".repeat(64),
        },
    )
    .unwrap();
    write_pending_migration(
        &f.home,
        &build_pending_record(
            None,
            "0.113.4",
            "0.114.0",
            1,
            2,
            &"a".repeat(64),
            "2026-12-09T10:00:00Z",
        ),
    )
    .unwrap();

    let out = f.run(&[
        "__migrate",
        "--from-version",
        "0.114.0",
        "--to-version",
        "0.113.4",
    ]);
    assert!(
        out.status.success(),
        "downgrade migration failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!live_dir.exists());
    assert!(!f.home.join(".cache/brain/startup.lock").exists());
    assert!(!installed_version_path(&f.home).exists());
    assert!(!pending_migration_path(&f.home).exists());
}
