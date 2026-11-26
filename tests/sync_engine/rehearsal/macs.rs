//! The rehearsal's Macs and remote (plan unit M6.6): each Mac is a scratch
//! home whose registry names a root cloned from the workspace, or an empty
//! one, with a legacy `sync` block; the remote holds a clone of the root
//! beside a legacy workspace manifest, as the legacy bucket does.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

use brain::users::UsersStore;
use brain::workspace::{
    MachineRegistry, REGISTRY_SCHEMA_VERSION, RegistryStore, WorkspaceId, WorkspaceName,
    WorkspaceRecord,
};
use serde_json::{Value, json};

use super::scratch::clone_tree;
use crate::support::{Mac, WORKSPACE, World, stdout};

/// The bucket and path the `sync` blocks name: the legacy tree is
/// `<remote>/fixture/rehearsal` and the store lives inside it.
const BUCKET: &str = "fixture";
const PATH: &str = "rehearsal";
/// The workspace manifest, below a root and below the legacy tree.
const MANIFEST: &str = ".config/workspace.json";
/// A Brain from before the new engine, as the legacy manifest's minimum.
const LEGACY_MINIMUM: &str = "0.108.3";

/// Set to show, in the terminal only, output that may name workspace files.
pub const SHOW_PATHS: &str = "BRAIN_REHEARSAL_SHOW_PATHS";

/// The workspace being rehearsed.
pub struct Source {
    pub root: PathBuf,
    id: WorkspaceId,
    user: String,
    manifest: Value,
}

impl Source {
    /// The workspace at `root`, read from its manifest and users.
    pub fn open(root: &Path) -> Self {
        let bytes = std::fs::read(root.join(MANIFEST))
            .expect("BRAIN_REHEARSAL_ROOT has no .config/workspace.json: not a workspace root");
        let manifest: Value = serde_json::from_slice(&bytes).expect("the manifest is JSON");
        let id = manifest["workspace_id"]
            .as_str()
            .and_then(|id| WorkspaceId::parse(id).ok())
            .expect("the manifest names a workspace UUID");
        let user = UsersStore::load_from(&root.join(".config/users.json"))
            .ok()
            .and_then(|users| users.users.first().map(|user| user.id.to_string()))
            .unwrap_or_else(|| "rehearsal".to_owned());
        Self {
            root: root.to_path_buf(),
            id,
            user,
            manifest,
        }
    }
}

/// What a Mac's root starts with.
pub enum Start {
    /// A copy-on-write clone of the workspace.
    Clone,
    /// Only the workspace manifest.
    Empty,
}

/// A Mac named `name` in `world` whose `sync` block is the legacy one, so
/// its next command binds it to the new engine.
pub fn mac(world: &World, name: &str, source: &Source, start: &Start) -> Mac {
    let base = world.dir().join(name);
    let mac = Mac {
        home: base.join("home"),
        config: base.join("config"),
        root: base.join("workspace"),
        state: base
            .join("home/.cache/brain/workspaces")
            .join(source.id.to_string())
            .join("sync-v2"),
    };
    for directory in [&mac.home, &mac.config] {
        std::fs::create_dir_all(directory).expect("a Mac directory");
    }
    match start {
        Start::Clone => clone_tree(&source.root, &mac.root),
        Start::Empty => {
            let manifest = mac.root.join(MANIFEST);
            std::fs::create_dir_all(manifest.parent().expect("a parent")).expect(".config");
            std::fs::copy(source.root.join(MANIFEST), manifest).expect("the manifest");
        }
    }
    register(&mac, source);
    world.track(&mac.state);
    mac
}

fn register(mac: &Mac, source: &Source) {
    let name = WorkspaceName::parse(WORKSPACE).expect("the workspace name");
    let mut env = serde_json::Map::new();
    env.insert(
        "sync".to_owned(),
        json!({
            "enabled": true,
            "b2_bucket": BUCKET,
            "b2_path": PATH,
            "b2_key_id": "fixture-id",
            "b2_app_key": "fixture-key",
            "watch": false,
            "debounce_ms": 200,
        }),
    );
    RegistryStore::from_path(mac.config.join("brain/env.json"))
        .replace(&MachineRegistry {
            schema_version: REGISTRY_SCHEMA_VERSION,
            default_workspace: name.clone(),
            workspaces: BTreeMap::from([(
                name,
                WorkspaceRecord {
                    workspace_id: source.id,
                    root: mac.root.clone(),
                    aliases: BTreeSet::new(),
                    local_user_id: source.user.clone(),
                    receiver_enabled: false,
                    env,
                },
            )]),
            env: serde_json::Map::new(),
        })
        .expect("the registry");
}

/// Seeds the remote as the legacy engine left the bucket: a clone of the
/// root, with the legacy workspace manifest an older Brain wrote.
pub fn seed_remote(world: &World, source: &Source) {
    let legacy = world.remote().join(BUCKET).join(PATH);
    clone_tree(&source.root, &legacy);
    let mut manifest = source.manifest.clone();
    manifest["minimum_brain_version"] = Value::String(LEGACY_MINIMUM.to_owned());
    let mut bytes = serde_json::to_vec_pretty(&manifest).expect("the legacy manifest");
    bytes.push(b'\n');
    std::fs::write(legacy.join(MANIFEST), bytes).expect("the legacy manifest");
}

/// Runs the binary as `mac` and returns how long it took. A failure shows
/// the output only with [`SHOW_PATHS`] set, since it may name files.
pub fn run(world: &World, mac: &Mac, args: &[&str], what: &str) -> (Output, Duration) {
    let started = Instant::now();
    let output = world.brain(mac, args);
    let took = started.elapsed();
    if !output.status.success() {
        if std::env::var_os(SHOW_PATHS).is_some() {
            eprintln!(
                "TERMINAL ONLY, may name workspace files: {what}\nstdout:\n{}\nstderr:\n{}",
                stdout(&output),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        panic!(
            "{what} failed with {}; set {SHOW_PATHS}=1 to see its output",
            output.status
        );
    }
    (output, took)
}

/// How many conflicts `mac` lists.
pub fn conflict_count(world: &World, mac: &Mac) -> usize {
    let args = ["-w", WORKSPACE, "sync", "conflicts", "--json"];
    let (output, _) = run(world, mac, &args, "brain sync conflicts --json");
    let listed: Value = serde_json::from_str(&stdout(&output)).expect("JSON");
    listed["conflicts"].as_array().map_or(0, Vec::len)
}
