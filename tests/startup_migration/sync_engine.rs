// The startup migration that binds workspaces to the new sync engine (plan
// unit M6.1, design 5): `up` binds every complete legacy `sync` block,
// `down` puts the legacy workspace manifest back and removes the binding.
//
// `down` reaches the remote through `rclone`; a fake one first on `PATH`
// serves a local directory and records every invocation.

use std::collections::BTreeMap;

/// The version before the sync engine migration.
const BEFORE: &str = "0.111.0";
const BUCKET: &str = "fixture";
const STORE_EXCLUDE: &str = "/brain-sync-v2/**";

const FAKE_RCLONE: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$FAKE_RCLONE_LOG"
if [ -n "$FAKE_RCLONE_UNREACHABLE" ]; then
  echo "Failed to create file system: dial tcp: lookup api.example.invalid: no such host" >&2
  exit 1
fi
path="$FAKE_RCLONE_REMOTE/${2#*:}"
case "$1" in
  cat)
    [ -f "$path" ] || { echo "error listing: directory not found" >&2; exit 3; }
    cat "$path" ;;
  lsf)
    [ -d "$path" ] || { echo "error listing: directory not found" >&2; exit 3; }
    for entry in "$path"/* "$path"/.[!.]*; do
      if [ -f "$entry" ]; then basename "$entry"; fi
    done
    exit 0 ;;
  copyto)
    case "$3" in
      *"$FAKE_RCLONE_REFUSE_WRITE"*)
        if [ -n "$FAKE_RCLONE_REFUSE_WRITE" ]; then
          echo "Failed to copy: connection reset by peer" >&2
          exit 1
        fi ;;
    esac
    target="$FAKE_RCLONE_REMOTE/${3#*:}"
    mkdir -p "$(dirname "$target")" && cp "$2" "$target" ;;
  *)
    echo "unexpected rclone call: $*" >&2
    exit 2 ;;
esac
"#;

/// A machine whose registry holds the given workspaces, a fake `rclone`,
/// and the directory that fake serves as the remote.
struct Machine {
    _temporary: tempfile::TempDir,
    home: PathBuf,
    config: PathBuf,
    bin: PathBuf,
    remote: PathBuf,
    log: PathBuf,
    ids: BTreeMap<String, String>,
}

/// One registered workspace: its name, UUID and `sync` block.
type Spec<'a> = (&'a str, &'a str, Option<Value>);

impl Machine {
    fn new(workspaces: &[Spec<'_>]) -> Self {
        let temporary = tempfile::tempdir().expect("a temporary root");
        let home = temporary.path().join("home");
        let config = temporary.path().join("config");
        let bin = temporary.path().join("bin");
        let remote = temporary.path().join("remote");
        for directory in [&home, &config, &bin, &remote] {
            std::fs::create_dir_all(directory).expect("a machine directory");
        }
        let rclone = bin.join("rclone");
        std::fs::write(&rclone, FAKE_RCLONE).expect("the fake rclone");
        std::fs::set_permissions(&rclone, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("an executable fake");
        let mut records = serde_json::Map::new();
        let mut ids = BTreeMap::new();
        for (name, id, sync) in workspaces {
            let root = temporary.path().join("roots").join(name);
            std::fs::create_dir_all(&root).expect("a workspace root");
            brain::workspace::WorkspaceManifest::new(
                brain::workspace::WorkspaceId::parse(id).expect("a UUID"),
            )
            .write_new(&root)
            .expect("the workspace manifest");
            let mut env = serde_json::Map::new();
            if let Some(sync) = sync {
                env.insert("sync".to_owned(), sync.clone());
            }
            records.insert(
                (*name).to_owned(),
                json!({
                    "workspace_id": id,
                    "root": root,
                    "aliases": [],
                    "local_user_id": "member",
                    "receiver_enabled": false,
                    "env": env,
                }),
            );
            ids.insert((*name).to_owned(), (*id).to_owned());
        }
        std::fs::create_dir_all(config.join("brain")).expect("the brain config");
        std::fs::write(
            config.join("brain/env.json"),
            serde_json::to_vec_pretty(&json!({
                "schema_version": 4,
                "default_workspace": workspaces[0].0,
                "workspaces": records,
            }))
            .expect("registry JSON"),
        )
        .expect("the registry");
        let log = temporary.path().join("rclone.log");
        Self {
            _temporary: temporary,
            home,
            config,
            bin,
            remote,
            log,
            ids,
        }
    }

    fn brain(&self, arguments: &[&str], extra: &[(&str, &str)]) -> Output {
        let path = format!("{}:/usr/bin:/bin", self.bin.display());
        let mut command = Command::new(BRAIN);
        for name in [
            "BRAIN_WORKSPACE_ID",
            "BRAIN_WORKSPACE",
            "BRAIN_REQUIRE_WORKSPACE",
        ] {
            command.env_remove(name);
        }
        command
            .args(arguments)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.config)
            .env("NO_COLOR", "1")
            .env("PATH", path)
            .env("FAKE_RCLONE_LOG", &self.log)
            .env("FAKE_RCLONE_REMOTE", &self.remote)
            .envs(extra.iter().copied())
            .output()
            .expect("run brain")
    }

    /// Crosses the migration upward, as the installer does after an upgrade.
    fn upgrade(&self) -> Output {
        self.brain(
            &[
                "__migrate",
                "--from-version",
                BEFORE,
                "--to-version",
                env!("CARGO_PKG_VERSION"),
            ],
            &[],
        )
    }

    /// Reconciles the current version, as every ordinary command does.
    fn reconcile(&self) -> Output {
        let version = env!("CARGO_PKG_VERSION");
        self.brain(
            &[
                "__migrate",
                "--from-version",
                version,
                "--to-version",
                version,
            ],
            &[],
        )
    }

    /// Crosses the migration downward, as the installer does before a downgrade.
    fn downgrade(&self, extra: &[(&str, &str)]) -> Output {
        self.brain(
            &[
                "__migrate",
                "--from-version",
                env!("CARGO_PKG_VERSION"),
                "--to-version",
                BEFORE,
            ],
            extra,
        )
    }

    fn registry_bytes(&self) -> Vec<u8> {
        std::fs::read(self.config.join("brain/env.json")).expect("the registry")
    }

    /// `name`'s `sync` block, or `Value::Null` when it has none.
    fn sync(&self, name: &str) -> Value {
        let registry: Value = serde_json::from_slice(&self.registry_bytes()).expect("JSON");
        registry["workspaces"][name]["env"]["sync"].clone()
    }

    /// `name`'s engine state directory.
    fn state(&self, name: &str) -> PathBuf {
        self.home
            .join(".cache/brain/workspaces")
            .join(&self.ids[name])
            .join("sync-v2")
    }

    /// The fake rclone's invocations, one argument line each.
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Writes `bytes` at `key` under the fake remote.
    fn put(&self, key: &str, bytes: &[u8]) {
        let path = self.remote.join(key);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a remote directory");
        std::fs::write(path, bytes).expect("a remote file");
    }

    fn get(&self, key: &str) -> Vec<u8> {
        std::fs::read(self.remote.join(key)).expect("a remote file")
    }
}

/// A complete `sync` block for `bucket`, with `extra` keys merged in.
fn complete(bucket: &str, extra: &Value) -> Value {
    let mut block = json!({
        "enabled": true,
        "b2_bucket": bucket,
        "b2_path": "",
        "b2_key_id": "fixture-id",
        "b2_app_key": "fixture-key",
    });
    for (key, value) in extra.as_object().expect("an object") {
        block[key] = value.clone();
    }
    block
}

/// A portable manifest for `id` requiring `minimum`.
fn manifest(id: &str, minimum: &str) -> Vec<u8> {
    format!(
        "{{\n  \"schema_version\": 1,\n  \"workspace_id\": \"{id}\",\n  \"receiver_ingress_id\": \"9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d\",\n  \"minimum_brain_version\": \"{minimum}\"\n}}\n"
    )
    .into_bytes()
}

fn assert_ok(output: &Output, what: &str) {
    assert!(
        output.status.success(),
        "{what} failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

const NORTH: &str = "3b7f2c1e-5d4a-4e8b-9c6f-0a1b2c3d4e5f";
const SOUTH: &str = "6c1d2e3f-4a5b-4c6d-8e7f-9a0b1c2d3e4f";
const EAST: &str = "7d2e3f4a-5b6c-4d7e-9f8a-0b1c2d3e4f5a";
const WEST: &str = "8e3f4a5b-6c7d-4e8f-a09b-1c2d3e4f5a6b";
const CENTRE: &str = "9f4a5b6c-7d8e-4f9a-b0ac-2d3e4f5a6b7c";

#[test]
fn up_binds_only_complete_sync_blocks() {
    let disabled = json!({"enabled": false, "b2_bucket": BUCKET});
    let switched_off = complete(BUCKET, &json!({"enabled": false}));
    let partial = json!({"enabled": true, "b2_bucket": BUCKET, "b2_key_id": "fixture-id"});
    let machine = Machine::new(&[
        ("north", NORTH, Some(complete(BUCKET, &json!({})))),
        ("south", SOUTH, None),
        ("east", EAST, Some(disabled.clone())),
        ("west", WEST, Some(partial.clone())),
        ("centre", CENTRE, Some(switched_off.clone())),
    ]);

    assert_ok(&machine.upgrade(), "the upgrade");

    let north = machine.sync("north");
    assert_eq!(north["protocol"], 2);
    assert_eq!(north["v2_path"], "brain-sync-v2");
    assert_eq!(north["exclude"], json!([STORE_EXCLUDE]));
    assert_eq!(machine.sync("south"), Value::Null);
    assert_eq!(machine.sync("east"), disabled);
    assert_eq!(machine.sync("west"), partial);
    assert_eq!(
        machine.sync("centre"),
        switched_off,
        "complete but disabled"
    );
}

#[test]
fn up_is_idempotent_and_keeps_other_keys() {
    let extra = json!({
        "debounce_ms": 200,
        "max_size": "100M",
        "exclude": ["**/scratch/**"],
        "a_future_key": {"nested": [1, 2]},
    });
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &extra)))]);

    assert_ok(&machine.upgrade(), "the upgrade");
    let first = machine.registry_bytes();
    assert_ok(&machine.reconcile(), "the first reconcile");
    assert_ok(&machine.reconcile(), "the second reconcile");

    assert_eq!(
        machine.registry_bytes(),
        first,
        "a bound registry is left alone"
    );
    let north = machine.sync("north");
    assert_eq!(north["debounce_ms"], 200);
    assert_eq!(north["max_size"], "100M");
    assert_eq!(north["a_future_key"], json!({"nested": [1, 2]}));
    assert_eq!(north["b2_app_key"], "fixture-key");
    assert_eq!(north["exclude"], json!(["**/scratch/**", STORE_EXCLUDE]));
    assert_eq!(north["protocol"], 2);
}

#[test]
fn up_adds_the_store_exclude_exactly_once() {
    let machine = Machine::new(&[
        (
            "north",
            NORTH,
            Some(complete(BUCKET, &json!({"exclude": [STORE_EXCLUDE]}))),
        ),
        (
            "south",
            SOUTH,
            Some(complete("pinned", &json!({"protocol": 1}))),
        ),
    ]);

    assert_ok(&machine.upgrade(), "the upgrade");
    assert_ok(&machine.reconcile(), "a reconcile");

    assert_eq!(machine.sync("north")["exclude"], json!([STORE_EXCLUDE]));
    let south = machine.sync("south");
    assert_eq!(south["exclude"], json!([STORE_EXCLUDE]));
    assert_eq!(south["protocol"], 1, "the pin is kept");

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    assert_eq!(machine.sync("north")["exclude"], json!([STORE_EXCLUDE]));
    assert_eq!(machine.sync("south")["exclude"], json!([STORE_EXCLUDE]));
}

#[test]
fn up_leaves_an_explicit_protocol_alone() {
    let machine = Machine::new(&[
        (
            "north",
            NORTH,
            Some(complete(BUCKET, &json!({"protocol": 1}))),
        ),
        (
            "south",
            SOUTH,
            Some(complete("future", &json!({"protocol": 3}))),
        ),
        (
            "east",
            EAST,
            Some(complete(
                "bound",
                &json!({"protocol": 2, "v2_path": "store"}),
            )),
        ),
    ]);

    assert_ok(&machine.upgrade(), "the upgrade");

    let north = machine.sync("north");
    assert_eq!(north["protocol"], 1);
    assert!(north.get("v2_path").is_none(), "{north}");
    let south = machine.sync("south");
    assert_eq!(south["protocol"], 3);
    assert!(south.get("v2_path").is_none(), "{south}");
    let east = machine.sync("east");
    assert_eq!(east["protocol"], 2);
    assert_eq!(east["v2_path"], "store");
    assert_eq!(east["exclude"], json!(["/store/**"]));
}

#[test]
fn down_removes_the_binding_and_keeps_the_v2_state() {
    let machine = Machine::new(&[(
        "north",
        NORTH,
        Some(complete(BUCKET, &json!({"debounce_ms": 200}))),
    )]);
    assert_ok(&machine.upgrade(), "the upgrade");
    std::fs::create_dir_all(machine.state("north")).expect("the state directory");
    std::fs::write(machine.state("north").join("ledger.db"), b"kept").expect("a state file");

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    let north = machine.sync("north");
    assert!(north.get("protocol").is_none(), "{north}");
    assert!(north.get("v2_path").is_none(), "{north}");
    assert_eq!(north["exclude"], json!([STORE_EXCLUDE]));
    assert_eq!(north["debounce_ms"], 200);
    assert_eq!(
        std::fs::read(machine.state("north").join("ledger.db")).expect("the state file"),
        b"kept"
    );
}

#[test]
fn down_restores_the_saved_manifest() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let original = manifest(NORTH, "0.105.0");
    machine.put("fixture/brain-sync-v2/legacy-manifest.json", &original);
    machine.put(
        "fixture/.config/workspace.json",
        &manifest(NORTH, env!("CARGO_PKG_VERSION")),
    );

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    assert_eq!(machine.get("fixture/.config/workspace.json"), original);
    assert_eq!(
        machine.get("fixture/brain-sync-v2/legacy-manifest.json"),
        original,
        "the store's copy is kept"
    );
    let calls = machine.calls();
    assert!(
        calls.iter().any(|call| call.starts_with("copyto ")
            && call.contains("BRAIN:fixture/.config/workspace.json")),
        "{calls:?}"
    );
    assert!(machine.sync("north").get("protocol").is_none());
}

#[test]
fn down_fails_cleanly_when_the_remote_is_unreachable() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let before = machine.registry_bytes();

    let output = machine.downgrade(&[("FAKE_RCLONE_UNREACHABLE", "1")]);

    assert!(!output.status.success(), "the downgrade must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("north"), "{stderr}");
    assert!(stderr.contains("needs the network"), "{stderr}");
    assert!(stderr.contains("workspace manifest"), "{stderr}");
    assert_eq!(machine.sync("north")["protocol"], 2);
    assert_eq!(machine.registry_bytes(), before, "nothing changed");
}

#[test]
fn down_makes_no_remote_write_when_nothing_was_saved() {
    let machine = Machine::new(&[
        ("north", NORTH, Some(complete("no-store", &json!({})))),
        ("south", SOUTH, Some(complete("empty-store", &json!({})))),
    ]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put("empty-store/brain-sync-v2/format.json", b"{}");
    machine.put(
        "no-store/.config/workspace.json",
        &manifest(NORTH, "0.105.0"),
    );

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    let calls = machine.calls();
    assert!(!calls.is_empty(), "the remote was read");
    for call in &calls {
        assert!(
            call.starts_with("cat ") || call.starts_with("lsf "),
            "a remote write: {call}"
        );
    }
    assert!(machine.sync("north").get("protocol").is_none());
    assert!(machine.sync("south").get("protocol").is_none());
}

#[test]
fn down_makes_no_remote_write_when_the_manifest_is_already_restored() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let original = manifest(NORTH, "0.105.0");
    machine.put("fixture/brain-sync-v2/legacy-manifest.json", &original);
    machine.put("fixture/.config/workspace.json", &original);

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    let calls = machine.calls();
    assert!(
        calls.iter().any(|call| call.starts_with("cat ")
            && call.contains("BRAIN:fixture/.config/workspace.json")),
        "the remote manifest was compared: {calls:?}"
    );
    assert!(
        calls.iter().all(|call| !call.starts_with("copyto ")),
        "{calls:?}"
    );
    assert!(machine.sync("north").get("protocol").is_none());
}

#[test]
fn down_refuses_a_saved_manifest_of_another_workspace() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put(
        "fixture/brain-sync-v2/legacy-manifest.json",
        &manifest(SOUTH, "0.105.0"),
    );
    let raised = manifest(NORTH, env!("CARGO_PKG_VERSION"));
    machine.put("fixture/.config/workspace.json", &raised);

    let output = machine.downgrade(&[]);

    assert!(!output.status.success(), "the downgrade must refuse");
    assert_eq!(machine.get("fixture/.config/workspace.json"), raised);
    assert_eq!(machine.sync("north")["protocol"], 2);
}

/// A block bound by hand or by setup: `protocol` 2 with its store path.
fn bound(bucket: &str, extra: &Value) -> Value {
    let mut block = complete(bucket, &json!({"protocol": 2, "v2_path": "brain-sync-v2"}));
    for (key, value) in extra.as_object().expect("an object") {
        block[key] = value.clone();
    }
    block
}

#[test]
fn down_restores_the_manifest_of_a_disabled_workspace() {
    let machine = Machine::new(&[(
        "north",
        NORTH,
        Some(bound(BUCKET, &json!({"enabled": false}))),
    )]);
    let original = manifest(NORTH, "0.105.0");
    machine.put("fixture/brain-sync-v2/legacy-manifest.json", &original);
    machine.put(
        "fixture/.config/workspace.json",
        &manifest(NORTH, env!("CARGO_PKG_VERSION")),
    );

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    assert_eq!(machine.get("fixture/.config/workspace.json"), original);
    let north = machine.sync("north");
    assert!(north.get("protocol").is_none(), "{north}");
    assert_eq!(north["enabled"], false);
}

#[test]
fn down_refuses_a_bound_block_without_credentials() {
    let block = json!({"enabled": true, "b2_bucket": BUCKET, "protocol": 2});
    let machine = Machine::new(&[("north", NORTH, Some(block.clone()))]);

    let output = machine.downgrade(&[]);

    assert!(!output.status.success(), "the downgrade must refuse");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("north"), "{stderr}");
    assert!(stderr.contains("credentials"), "{stderr}");
    assert_eq!(machine.sync("north"), block, "nothing changed");
}

#[test]
fn down_restores_the_copy_kept_in_the_state_directory() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let original = manifest(NORTH, "0.105.0");
    std::fs::create_dir_all(machine.state("north")).expect("the state directory");
    std::fs::write(
        machine.state("north").join("legacy-manifest.json"),
        &original,
    )
    .expect("the kept copy");
    machine.put("fixture/brain-sync-v2/format.json", b"{}");
    machine.put(
        "fixture/.config/workspace.json",
        &manifest(NORTH, env!("CARGO_PKG_VERSION")),
    );

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    assert_eq!(machine.get("fixture/.config/workspace.json"), original);
    assert!(machine.sync("north").get("protocol").is_none());
}

#[test]
fn down_refuses_a_raised_remote_manifest_with_no_saved_copy() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    let raised = manifest(NORTH, env!("CARGO_PKG_VERSION"));
    machine.put("fixture/.config/workspace.json", &raised);

    let output = machine.downgrade(&[]);

    assert!(!output.status.success(), "the downgrade must refuse");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("north"), "{stderr}");
    assert!(stderr.contains("no saved copy"), "{stderr}");
    assert_eq!(machine.get("fixture/.config/workspace.json"), raised);
    assert_eq!(machine.sync("north")["protocol"], 2);
}

#[test]
fn a_failed_write_keeps_its_workspace_bound_and_names_the_ones_returned() {
    let machine = Machine::new(&[
        ("north", NORTH, Some(complete("alpha-bucket", &json!({})))),
        ("south", SOUTH, Some(complete("beta-bucket", &json!({})))),
    ]);
    assert_ok(&machine.upgrade(), "the upgrade");
    for (bucket, id) in [("alpha-bucket", NORTH), ("beta-bucket", SOUTH)] {
        machine.put(
            &format!("{bucket}/brain-sync-v2/legacy-manifest.json"),
            &manifest(id, "0.105.0"),
        );
        machine.put(
            &format!("{bucket}/.config/workspace.json"),
            &manifest(id, env!("CARGO_PKG_VERSION")),
        );
    }

    let output = machine.downgrade(&[("FAKE_RCLONE_REFUSE_WRITE", "beta-bucket")]);

    assert!(!output.status.success(), "the downgrade must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("south stays on the new sync engine"),
        "{stderr}"
    );
    assert!(stderr.contains("already returned: north"), "{stderr}");
    assert!(!stderr.contains("Nothing was changed"), "{stderr}");
    assert!(machine.sync("north").get("protocol").is_none());
    assert_eq!(
        machine.get("alpha-bucket/.config/workspace.json"),
        manifest(NORTH, "0.105.0")
    );
    assert_eq!(machine.sync("south")["protocol"], 2);
}
