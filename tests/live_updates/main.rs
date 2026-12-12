mod downgrade;
mod upgrade;

use std::fs;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use brain::workspace::{WorkspaceId, WorkspaceManifest};
use serde_json::json;
use sha2::{Digest as _, Sha256};

const WORKSPACE_ID: &str = "11111111-1111-4111-8111-111111111111";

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

        let workspace_id = WorkspaceId::parse(WORKSPACE_ID).unwrap();
        WorkspaceManifest::new(workspace_id)
            .write_new(&root)
            .unwrap();

        let config_dir = home.join(".config/brain");
        fs::create_dir_all(config_dir.join("migrations")).unwrap();
        fs::write(config_dir.join("migrations/version"), recorded_version).unwrap();
        let env_json = json!({
            "schema_version": 4,
            "default_workspace": "alpha",
            "workspaces": {
                "alpha": {
                    "workspace_id": WORKSPACE_ID,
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

    fn run_refresh_phase(
        &self,
        target_binary: &Path,
        target_version: &str,
        phase: &str,
        target_sha: &str,
        from_version: &str,
    ) -> Output {
        self.run(&[
            "__refresh-workspace-skills",
            "--target-binary",
            target_binary.to_str().unwrap(),
            "--target-version",
            target_version,
            "--phase",
            phase,
            "--expected-target-sha256",
            target_sha,
            "--from-version",
            from_version,
        ])
    }

    fn run_refresh_apply(
        &self,
        target_binary: &Path,
        target_version: &str,
        target_sha: &str,
        from_version: &str,
        installed_binary: &Path,
        installed_sha: &str,
    ) -> Output {
        self.run(&[
            "__refresh-workspace-skills",
            "--target-binary",
            target_binary.to_str().unwrap(),
            "--target-version",
            target_version,
            "--phase",
            "apply",
            "--expected-target-sha256",
            target_sha,
            "--from-version",
            from_version,
            "--replace-binary",
            installed_binary.to_str().unwrap(),
            "--expected-installed-sha256",
            installed_sha,
        ])
    }

    fn assert_refresh_phase_succeeds(
        &self,
        target_binary: &Path,
        target_version: &str,
        phase: &str,
        target_sha: &str,
        from_version: &str,
    ) {
        let output = self.run_refresh_phase(
            target_binary,
            target_version,
            phase,
            target_sha,
            from_version,
        );
        assert!(
            output.status.success(),
            "phase={phase} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn assert_prepare_and_preflight(
        &self,
        target_binary: &Path,
        target_version: &str,
        target_sha: &str,
        from_version: &str,
    ) {
        self.assert_refresh_phase_succeeds(
            target_binary,
            target_version,
            "prepare",
            target_sha,
            from_version,
        );
        self.assert_refresh_phase_succeeds(
            target_binary,
            target_version,
            "preflight",
            target_sha,
            from_version,
        );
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
    let mut buffer = [0u8; 8192];
    loop {
        let bytes_read = file.read(&mut buffer).unwrap();
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }
    format!("{:x}", hasher.finalize())
}
