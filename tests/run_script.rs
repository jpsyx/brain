use std::fs::File;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

fn executable(path: &Path, contents: &str) {
    std::fs::write(path, contents).expect("write executable");
    let mut permissions = std::fs::metadata(path)
        .expect("executable metadata")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(path, permissions).expect("executable permissions");
}

fn set_modified(path: &Path, seconds_ago: u64) {
    File::options()
        .write(true)
        .open(path)
        .expect("open for mtime")
        .set_modified(SystemTime::now() - Duration::from_secs(seconds_ago))
        .expect("set mtime");
}

struct Fixture {
    _temporary: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    tools: PathBuf,
    cargo_log: PathBuf,
}

impl Fixture {
    /// A checkout whose binary is newer than every source, so a launch
    /// starts out needing no build.
    fn new() -> Self {
        let temporary = tempfile::tempdir().expect("temporary root");
        let root = temporary.path().join("source");
        let home = temporary.path().join("home");
        let tools = temporary.path().join("tools");
        let cargo_log = temporary.path().join("cargo.log");
        for directory in [
            root.join("src"),
            root.join("crates/a/src"),
            root.join("target/release"),
            home.clone(),
            tools.clone(),
        ] {
            std::fs::create_dir_all(directory).expect("fixture directory");
        }
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("run.sh"),
            root.join("run.sh"),
        )
        .expect("copy run.sh");
        let sources = [
            root.join("Cargo.toml"),
            root.join("src/main.rs"),
            root.join("crates/a/Cargo.toml"),
            root.join("crates/a/src/lib.rs"),
        ];
        for source in &sources {
            std::fs::write(source, "").expect("source file");
            set_modified(source, 300);
        }
        let bin = root.join("target/release/brain");
        executable(&bin, "#!/bin/sh\necho 'brain 0.0.0'\n");
        set_modified(&bin, 200);
        executable(
            &tools.join("cargo"),
            "#!/bin/sh\necho \"cargo $*\" >> \"$CARGO_LOG\"\n",
        );
        Self {
            _temporary: temporary,
            root,
            home,
            tools,
            cargo_log,
        }
    }

    fn launch(&self) -> Output {
        let path = format!(
            "{}:{}",
            self.tools.display(),
            std::env::var("PATH").expect("PATH")
        );
        Command::new("bash")
            .arg(self.root.join("run.sh"))
            .arg("--version")
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .env("CARGO_LOG", &self.cargo_log)
            .env("PATH", path)
            .output()
            .expect("run run.sh")
    }

    fn cargo_calls(&self) -> usize {
        std::fs::read_to_string(&self.cargo_log)
            .unwrap_or_default()
            .lines()
            .count()
    }
}

#[test]
fn an_up_to_date_binary_launches_without_building() {
    let fixture = Fixture::new();

    let output = fixture.launch();

    assert!(output.status.success());
    assert_eq!(fixture.cargo_calls(), 0);
}

#[test]
fn a_changed_workspace_crate_builds_once_then_launches_without_building() {
    let fixture = Fixture::new();
    set_modified(&fixture.root.join("crates/a/src/lib.rs"), 100);

    let first = fixture.launch();
    let second = fixture.launch();

    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(second.status.success());
    assert_eq!(String::from_utf8_lossy(&second.stdout), "brain 0.0.0\n");
    assert_eq!(fixture.cargo_calls(), 1, "the second launch must not build");
}

#[test]
fn a_changed_workspace_crate_manifest_triggers_a_build() {
    let fixture = Fixture::new();
    set_modified(&fixture.root.join("crates/a/Cargo.toml"), 100);

    let output = fixture.launch();

    assert!(output.status.success());
    assert_eq!(fixture.cargo_calls(), 1);
}
