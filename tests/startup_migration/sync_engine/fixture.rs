// The fixture of the sync engine migration's tests (plan unit M6.1, design
// 5): a machine whose registry holds the given workspaces, and a fake
// `rclone` first on `PATH` that serves a local directory as the remote and
// records every invocation. `up.rs` binds, `down.rs` returns workspaces to
// the legacy engine, and `refusals.rs` is what `down` refuses or leaves
// half done.

use std::collections::BTreeMap;

/// The version before the sync engine migration.
const BEFORE: &str = "0.111.0";
const BUCKET: &str = "fixture";
const STORE_EXCLUDE: &str = "/brain-sync-v2/**";
/// The minimum genesis raises a legacy manifest to.
const RAISED: &str = brain::startup_migration::SYNC_ENGINE_VERSION;
/// An ingress the remote manifest gained while the new engine ran.
const NEW_INGRESS: &str = "1b2c3d4e-5f60-4718-9a2b-3c4d5e6f7a8b";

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
      if [ -f "$entry" ]; then basename "$entry"
      elif [ -d "$entry" ] && [ "$3" != "--files-only" ]; then echo "$(basename "$entry")/"
      fi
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

/// `manifest` with its receiver ingress replaced by `ingress`.
fn with_ingress(manifest: &[u8], ingress: &str) -> Vec<u8> {
    String::from_utf8(manifest.to_vec())
        .expect("UTF-8")
        .replace("9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d", ingress)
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

/// A block bound by hand or by setup: `protocol` 2 with its store path.
fn bound(bucket: &str, extra: &Value) -> Value {
    let mut block = complete(bucket, &json!({"protocol": 2, "v2_path": "brain-sync-v2"}));
    for (key, value) in extra.as_object().expect("an object") {
        block[key] = value.clone();
    }
    block
}
