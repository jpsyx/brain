//! The `engine` example as a separate process (plan unit M2.7): built once
//! per test run with the cargo that builds the tests, and run with a scratch
//! home so it never sees the real one.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::OnceLock;

/// One workspace the example syncs: its root, state and staging
/// directories, all under one parent.
pub struct Space {
    pub root: PathBuf,
    pub state: PathBuf,
    pub staging: PathBuf,
}

impl Space {
    /// `<dir>/<name>/{root,state,staging}`, with the root created.
    pub fn new(dir: &Path, name: &str) -> Self {
        let base = dir.join(name);
        let space = Self {
            root: base.join("root"),
            state: base.join("state"),
            staging: base.join("staging"),
        };
        fs::create_dir_all(&space.root).expect("create a workspace root");
        space
    }
}

/// The example binary, built on first use for the profile the tests run in.
pub fn binary() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(build)
}

// Ask cargo where it put the example: do not derive it from the test binary's
// path, because cargo may keep test binaries in a separate build directory,
// not `<target>/<profile>/deps`.
fn build() -> PathBuf {
    let running = std::env::current_exe().expect("the running test binary");
    let fallback = if cfg!(debug_assertions) {
        "dev"
    } else {
        "release"
    };
    let mut command = Command::new(env!("CARGO"));
    command
        .args([
            "build",
            "--quiet",
            "--message-format=json",
            "-p",
            "brain-sync",
            "--example",
            "engine",
            "--profile",
            profile_of(&running).unwrap_or(fallback),
        ])
        .stderr(Stdio::inherit())
        .current_dir(env!("CARGO_MANIFEST_DIR"));
    let output = command.output().expect("run cargo build");
    assert!(
        output.status.success(),
        "building the engine example failed"
    );
    example_executable(&String::from_utf8_lossy(&output.stdout))
        .expect("cargo reports the engine example's executable")
}

/// The cargo profile `test_binary` was built for, from the directory above
/// its `deps`; `None` outside cargo's layout.
pub fn profile_of(test_binary: &Path) -> Option<&str> {
    let deps = test_binary.parent()?;
    if deps.file_name()? != "deps" {
        return None;
    }
    match deps.parent()?.file_name()?.to_str()? {
        "debug" => Some("dev"),
        profile => Some(profile),
    }
}

/// The `executable` cargo's JSON messages give for the `engine` example.
fn example_executable(messages: &str) -> Option<PathBuf> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-artifact")
        .filter(|message| message["target"]["name"] == "engine")
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
}

/// The example's command line for `space` on the local remote `remote`,
/// with `HOME` and `XDG_CONFIG_HOME` at `home`.
fn command(space: &Space, remote: &Path, home: &Path, once: bool) -> Command {
    let mut command = Command::new(binary());
    command
        .arg(&space.root)
        .arg(&space.state)
        .arg(&space.staging)
        .arg(remote)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .stdin(Stdio::null());
    if once {
        command.arg("--once");
    }
    command
}

/// Starts the example looping on `space`, its output discarded.
pub fn spawn(space: &Space, remote: &Path, home: &Path) -> Child {
    command(space, remote, home, false)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the engine example")
}

/// Starts the example in `--runner` mode on `space` (plan unit M4.2), its
/// output discarded.
pub fn spawn_runner(space: &Space, remote: &Path, home: &Path) -> Child {
    command(space, remote, home, false)
        .arg("--runner")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the engine example as a runner")
}

/// Starts the example with `--once`, its output written to `log`.
pub fn spawn_once(space: &Space, remote: &Path, home: &Path, log: &Path) -> Child {
    let out = fs::File::create(log).expect("create the example's log");
    let err = out.try_clone().expect("share the example's log");
    command(space, remote, home, true)
        .stdout(out)
        .stderr(err)
        .spawn()
        .expect("start the engine example")
}

/// Runs the example with `--once` and returns its output. Panics, showing
/// the output, when it fails.
pub fn once(space: &Space, remote: &Path, home: &Path) -> Output {
    let output = command(space, remote, home, true)
        .output()
        .expect("run the engine example");
    assert!(
        output.status.success(),
        "the engine example failed: {}\nstdout:\n{}\nstderr:\n{}\nrcd.log:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        fs::read_to_string(space.state.join("rcd.log")).unwrap_or_default()
    );
    output
}

/// Kills, with `SIGKILL`, every process whose command line names `dir`:
/// examples and the rclone daemons a killed example left behind.
pub struct Reaper<'a>(pub &'a Path);

impl Drop for Reaper<'_> {
    fn drop(&mut self) {
        let _ = Command::new("pkill")
            .arg("-9")
            .arg("-f")
            .arg(self.0)
            .status();
    }
}
