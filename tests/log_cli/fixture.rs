use super::*;

pub(crate) const BRAIN_ID: &str = "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b";
pub(crate) const FAMILY_ID: &str = "e806258e-491a-436d-9db4-a5ca9903e0d4";

pub(crate) fn at(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    min: u32,
    sec: u32,
) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(year, month, day, hour, min, sec)
        .single()
        .expect("unambiguous local time")
}

pub(crate) fn executable(path: &Path, source: &str) {
    std::fs::write(path, source).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

pub(crate) struct Rig {
    _temp: tempfile::TempDir,
    pub(crate) home: PathBuf,
    pub(crate) bin: PathBuf,
    pub(crate) logs_dir: PathBuf,
}

impl Rig {
    pub(crate) fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let bin = home.join("bin");
        std::fs::create_dir(&bin).unwrap();
        executable(
            &bin.join("open"),
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$EXPORT_ARGS\"\n",
        );
        executable(
            &bin.join("pbcopy"),
            "#!/bin/sh\n/bin/cat > \"$EXPORT_COPY\"\necho native-clipboard-diagnostic >&2\nif [ \"$EXPORT_EXIT\" = 7 ]; then exit 7; fi\nexit 0\n",
        );
        let logs_dir = home.join(".cache/brain/logs");
        std::fs::create_dir_all(&logs_dir).unwrap();
        let brain_root = home.join("brain-root");
        let family_root = home.join("family-root");
        for (root, id) in [(&brain_root, BRAIN_ID), (&family_root, FAMILY_ID)] {
            brain::workspace::WorkspaceManifest::new(
                brain::workspace::WorkspaceId::parse(id).unwrap(),
            )
            .write_new(root)
            .unwrap();
            std::fs::write(
                root.join(".config/config.json"),
                r#"{"skills_auto_sync":false}"#,
            )
            .unwrap();
        }
        let env_dir = home.join("config/brain");
        std::fs::create_dir_all(env_dir.join("migrations")).unwrap();
        std::fs::write(
            env_dir.join("migrations/version"),
            env!("CARGO_PKG_VERSION"),
        )
        .unwrap();
        let registry = serde_json::json!({
            "schema_version": brain::workspace::REGISTRY_SCHEMA_VERSION,
            "default_workspace": "brain",
            "workspaces": {
                "brain": {
                    "workspace_id": BRAIN_ID,
                    "root": brain_root,
                    "aliases": [],
                    "local_user_id": "tester",
                    "receiver_enabled": false,
                    "env": {}
                },
                "family": {
                    "workspace_id": FAMILY_ID,
                    "root": family_root,
                    "aliases": [],
                    "local_user_id": "tester",
                    "receiver_enabled": false,
                    "env": {}
                }
            }
        });
        std::fs::write(
            env_dir.join("env.json"),
            serde_json::to_vec_pretty(&registry).unwrap(),
        )
        .unwrap();
        Self {
            _temp: temp,
            home,
            bin,
            logs_dir,
        }
    }

    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_brain"));
        command
            .env_clear()
            .env(brain_sync::durable::PLAIN_FSYNC_VAR, "1")
            .stdin(std::process::Stdio::null())
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .env("XDG_CACHE_HOME", self.home.join("cache"))
            .env("PATH", format!("{}:/usr/bin:/bin", self.bin.display()))
            .env("NO_COLOR", "1")
            .env("EXPORT_ARGS", self.home.join("opened"))
            .env("EXPORT_COPY", self.home.join("clipboard"))
            .current_dir(&self.home);
        command
    }

    pub(crate) fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }

    pub(crate) fn write_log(&self, name: &str, content: &str) -> PathBuf {
        let path = self.logs_dir.join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    pub(crate) fn workspace_paths(&self, id: &str) -> brain::workspace::WorkspacePaths {
        brain::workspace::WorkspacePaths::new(
            &self.home,
            brain::workspace::WorkspaceId::parse(id).unwrap(),
        )
    }

    pub(crate) fn write_tui_pointer(
        &self,
        workspace_id: &str,
        files: Vec<SessionLogFile>,
        current: &Path,
    ) {
        let paths = self.workspace_paths(workspace_id);
        let pointer = ActiveSessionPointer {
            pid: std::process::id(),
            generation: None,
            started_at: files
                .first()
                .map_or_else(Local::now, |file| file.started_at),
            current_path: current.to_path_buf(),
            files,
        };
        write_active_pointer(&workspace_active_logs_path(&paths), &pointer).unwrap();
    }
}

pub(crate) fn session_file(
    path: PathBuf,
    role: ProcessRole,
    workspace: &str,
    started: DateTime<Local>,
    is_current: bool,
) -> SessionLogFile {
    SessionLogFile {
        path,
        role,
        workspace: workspace.to_owned(),
        started_at: started,
        ended_at: (!is_current).then_some(started),
        is_current,
    }
}

pub(crate) fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub(crate) fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
