//! A world of Macs syncing through the real binary (plan unit M5.1).
//!
//! Every Mac has its own home, config and workspace root, and all of them
//! share one remote directory. An `rclone` shim first on `PATH` turns the
//! `BRAIN` remote into an alias for that directory, so production code needs
//! no test hook. It also turns off cloning, so a copy into the remote moves
//! bytes and a bandwidth limit holds it. Runners and their daemons inherit
//! the environment.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use brain::users::{USERS_SCHEMA_VERSION, User, UserId, Users, UsersStore};
use brain::workspace::{
    MachineRegistry, REGISTRY_SCHEMA_VERSION, RegistryStore, WorkspaceContext, WorkspaceId,
    WorkspaceManifest, WorkspaceName, WorkspaceRecord,
};

pub const WORKSPACE: &str = "family";
pub const WORKSPACE_ID: &str = "e806258e-491a-436d-9db4-a5ca9903e0d4";
/// The bucket the fixture's `sync` block names: the store lives at
/// `<remote>/<BUCKET>/brain-sync-v2`.
const BUCKET: &str = "fixture";
/// How long any awaited condition may take.
pub const LIVENESS: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(50);

pub const TASKS_HEADER: &str = "task_uuid,task_id,task_name,task_type,status,waiting_since,priority,due_date,hard_deadline,start_date,assigned_to,see_also,notes,project,energy_level,context,estimated_duration,blocked_by,defer_count,created_date,completed_date,last_touched,linear_issue,system_key\n";
const HABITS_HEADER: &str = "task_uuid,task_id,task_name,status,priority,due_date,hard_deadline,assigned_to,see_also,notes,project,energy_level,context,estimated_duration,ideal_time,recur_interval,recur_unit,created_date,completed_date,last_touched,system_key\n";

/// Variables a test's own environment may carry that would steer the binary
/// to another workspace.
pub const UNSET: [&str; 3] = [
    "BRAIN_WORKSPACE_ID",
    "BRAIN_WORKSPACE",
    "BRAIN_REQUIRE_WORKSPACE",
];

const SHIM: &str = r#"#!/bin/sh
export RCLONE_CONFIG_BRAIN_TYPE=alias
export RCLONE_CONFIG_BRAIN_REMOTE="$REMOTE_ROOT"
unset RCLONE_CONFIG_BRAIN_ACCOUNT RCLONE_CONFIG_BRAIN_KEY
export RCLONE_LOCAL_NO_CLONE=true
exec "$REAL_RCLONE" "$@"
"#;

pub struct World {
    dir: tempfile::TempDir,
    remote: PathBuf,
    shims: PathBuf,
    real_rclone: PathBuf,
    /// Every Mac's state directory, so `Drop` can stop its runner.
    states: RefCell<Vec<PathBuf>>,
    /// Released last, once every runner has stopped.
    _turn: super::load::Turn,
}

/// One Mac's directories.
pub struct Mac {
    pub home: PathBuf,
    pub config: PathBuf,
    pub root: PathBuf,
    /// The engine's state directory.
    pub state: PathBuf,
}

impl World {
    /// A world with an empty remote, or `None` (after saying so) when
    /// `rclone` is not installed.
    pub fn new() -> Option<Self> {
        let Some(real_rclone) = brain_sync::remote::daemon::find_rclone() else {
            eprintln!("skipping: rclone not on PATH");
            return None;
        };
        let turn = super::load::Turn::take();
        let dir = tempfile::tempdir().expect("a world directory");
        let remote = dir.path().join("remote");
        let shims = dir.path().join("bin");
        for directory in [&remote, &shims] {
            std::fs::create_dir_all(directory).expect("a world directory");
        }
        let shim = shims.join("rclone");
        std::fs::write(&shim, SHIM).expect("the rclone shim");
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
            .expect("an executable shim");
        Some(Self {
            dir,
            remote,
            shims,
            real_rclone,
            states: RefCell::new(Vec::new()),
            _turn: turn,
        })
    }

    /// The directory the `BRAIN` remote is an alias for.
    pub fn remote(&self) -> PathBuf {
        self.remote.clone()
    }

    /// The remote directory holding the v2 store.
    pub fn store(&self) -> PathBuf {
        self.remote.join(BUCKET).join("brain-sync-v2")
    }

    /// A Mac with a registry whose `sync` block is bound to protocol 2, a
    /// workspace manifest, one user with a persona and an empty task store.
    pub fn mac(&self, name: &str) -> Mac {
        let base = self.dir.path().join(name);
        let mac = Mac {
            home: base.join("home"),
            config: base.join("config"),
            root: base.join("workspace"),
            state: base
                .join("home/.cache/brain/workspaces")
                .join(WORKSPACE_ID)
                .join("sync-v2"),
        };
        for directory in [&mac.home, &mac.config, &mac.root] {
            std::fs::create_dir_all(directory).expect("a Mac directory");
        }
        let id = WorkspaceId::parse(WORKSPACE_ID).expect("the workspace UUID");
        WorkspaceManifest::new(id)
            .write_new(&mac.root)
            .expect("the workspace manifest");
        let workspace_name = WorkspaceName::parse(WORKSPACE).expect("the workspace name");
        let workspace = WorkspaceContext::new(
            &mac.home,
            id,
            workspace_name.clone(),
            &mac.root,
            "pablo",
            &mac.home,
        )
        .expect("the workspace");
        UsersStore::save(
            &workspace,
            &Users {
                schema_version: USERS_SCHEMA_VERSION,
                users: vec![User {
                    id: UserId::parse("pablo").expect("a user ID"),
                    name: "Pablo".to_owned(),
                    phones: Vec::new(),
                    emails: Vec::new(),
                    response_email: None,
                }],
            },
        )
        .expect("the users");
        brain::personalization::store::save_persona(
            &workspace,
            "pablo",
            &brain::personalization::persona::Persona {
                role: "tester".to_owned(),
                ..brain::personalization::persona::Persona::default()
            },
        )
        .expect("the persona");
        let tasks = mac.root.join("tasks");
        std::fs::create_dir_all(&tasks).expect("the task store");
        for (file, text) in [
            ("tasks.csv", TASKS_HEADER),
            ("habits.csv", HABITS_HEADER),
            (".tasks_next_id", "1\n"),
            (".habits_next_id", "1\n"),
        ] {
            std::fs::write(tasks.join(file), text).expect("a task store file");
        }
        let mut env = serde_json::Map::new();
        env.insert(
            "sync".to_owned(),
            serde_json::json!({
                "enabled": true,
                "b2_bucket": BUCKET,
                "b2_path": "",
                "b2_key_id": "fixture-id",
                "b2_app_key": "fixture-key",
                "protocol": 2,
                "debounce_ms": 200,
            }),
        );
        RegistryStore::from_path(mac.config.join("brain/env.json"))
            .replace(&MachineRegistry {
                schema_version: REGISTRY_SCHEMA_VERSION,
                default_workspace: workspace_name.clone(),
                workspaces: BTreeMap::from([(
                    workspace_name,
                    WorkspaceRecord {
                        workspace_id: id,
                        root: mac.root.clone(),
                        aliases: BTreeSet::new(),
                        local_user_id: "pablo".to_owned(),
                        receiver_enabled: false,
                        env,
                    },
                )]),
                env: serde_json::Map::new(),
            })
            .expect("the registry");
        self.states.borrow_mut().push(mac.state.clone());
        mac
    }

    /// Runs the binary as `mac`.
    pub fn brain(&self, mac: &Mac, args: &[&str]) -> Output {
        self.brain_with(mac, &[], args)
    }

    /// Runs the binary as `mac` with extra environment.
    pub fn brain_with(&self, mac: &Mac, env: &[(&str, &str)], args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_brain"));
        for name in UNSET {
            command.env_remove(name);
        }
        command
            .args(args)
            .envs(self.environment(mac))
            .envs(env.iter().copied())
            .current_dir(&mac.home)
            .output()
            .expect("run brain")
    }

    /// The environment every process run as `mac` gets, on top of the
    /// test's own minus [`UNSET`].
    pub fn environment(&self, mac: &Mac) -> Vec<(&'static str, OsString)> {
        let mut path = self.shims.clone().into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        vec![
            ("HOME", mac.home.clone().into_os_string()),
            ("XDG_CONFIG_HOME", mac.config.clone().into_os_string()),
            ("NO_COLOR", "1".into()),
            ("REMOTE_ROOT", self.remote.clone().into_os_string()),
            ("REAL_RCLONE", self.real_rclone.clone().into_os_string()),
            ("PATH", path),
        ]
    }

    /// Waits until `done`, or panics after 30 s naming `what` and listing
    /// the remote directory.
    pub fn wait_until(&self, what: &str, done: impl FnMut() -> bool) {
        self.wait_until_within(what, LIVENESS, done);
    }

    /// [`Self::wait_until`] with a longer limit, for work a throttle slows.
    pub fn wait_until_within(&self, what: &str, limit: Duration, done: impl FnMut() -> bool) {
        wait(what, limit, done, || listing(&self.remote).join("\n"));
    }
}

/// Waits until `done`, or panics after 30 s naming `what` and showing
/// `describe`.
pub fn wait_until_or(what: &str, done: impl FnMut() -> bool, describe: impl Fn() -> String) {
    wait(what, LIVENESS, done, describe);
}

fn wait(
    what: &str,
    limit: Duration,
    mut done: impl FnMut() -> bool,
    describe: impl Fn() -> String,
) {
    let deadline = Instant::now() + limit;
    while !done() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting until {what}; seen:\n{}",
            describe()
        );
        std::thread::sleep(POLL);
    }
}

impl Drop for World {
    fn drop(&mut self) {
        for state in self.states.borrow().iter() {
            if let Err(error) = brain_sync::client::stop_runner(state, Duration::from_secs(10)) {
                eprintln!("stopping the runner of {}: {error:#}", state.display());
            }
        }
    }
}

/// Panics with both streams unless `output` succeeded.
pub fn assert_success(output: &Output, what: &str) {
    assert!(
        output.status.success(),
        "{what} failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Every file below `directory`, relative to it, sorted.
pub fn listing(directory: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if let Ok(relative) = path.strip_prefix(directory) {
                found.push(relative.display().to_string());
            }
        }
    }
    found.sort();
    found
}

/// `objects/<aa>/<hex>` of `bytes` under `store`.
pub fn object_path(store: &Path, bytes: &[u8]) -> PathBuf {
    use sha2::Digest as _;
    let hex = format!("{:x}", sha2::Sha256::digest(bytes));
    store.join("objects").join(&hex[..2]).join(hex)
}

/// True when `store` holds at least one head.
pub fn has_head(store: &Path) -> bool {
    std::fs::read_dir(store.join("heads")).is_ok_and(|mut entries| {
        entries.any(|entry| {
            entry.is_ok_and(|entry| entry.file_name().to_string_lossy().ends_with(".json"))
        })
    })
}

/// The process's stderr as text.
pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The process's stdout as text.
pub fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `mac`'s sync status, read the way any client reads it.
pub fn status(mac: &Mac) -> brain_sync::client::Status {
    brain_sync::client::status(&mac.state).expect("the sync status")
}

/// Writes `bytes` to `path` under `mac`'s root, creating its directory.
pub fn write(mac: &Mac, path: &str, bytes: &[u8]) {
    let full = mac.root.join(path);
    std::fs::create_dir_all(full.parent().expect("a parent")).expect("a directory");
    std::fs::write(full, bytes).expect("a workspace file");
}

/// Changes `mac`'s workspace record in its registry.
pub fn edit_record(mac: &Mac, edit: impl FnOnce(&mut WorkspaceRecord)) {
    let path = mac.config.join("brain/env.json");
    let mut registry = RegistryStore::load_from(&path).expect("the registry");
    let name = WorkspaceName::parse(WORKSPACE).expect("the workspace name");
    edit(registry.workspaces.get_mut(&name).expect("the workspace"));
    RegistryStore::from_path(path)
        .replace(&registry)
        .expect("the registry");
}

fn sync_object(record: &mut WorkspaceRecord) -> &mut serde_json::Map<String, serde_json::Value> {
    record
        .env
        .get_mut("sync")
        .and_then(serde_json::Value::as_object_mut)
        .expect("a sync block")
}

/// Sets `key` in `mac`'s `sync` block.
pub fn set_sync(mac: &Mac, key: &str, value: serde_json::Value) {
    edit_record(mac, |record| {
        sync_object(record).insert(key.to_owned(), value);
    });
}

/// `mac`'s `sync` block as the registry holds it.
pub fn sync_block(mac: &Mac) -> serde_json::Value {
    let registry =
        RegistryStore::load_from(&mac.config.join("brain/env.json")).expect("the registry");
    let name = WorkspaceName::parse(WORKSPACE).expect("the workspace name");
    registry.workspaces[&name]
        .env
        .get("sync")
        .cloned()
        .unwrap_or_default()
}

/// Removes `key` from `mac`'s `sync` block: without `protocol`, a Mac is
/// configured for the legacy engine and not yet bound.
pub fn remove_sync(mac: &Mac, key: &str) {
    edit_record(mac, |record| {
        sync_object(record).remove(key);
    });
}
