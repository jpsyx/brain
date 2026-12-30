use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

const STOP_SHIM: &str = ".claude/brain-hooks/claude_stop_hook.py";
const REFUSAL: &str = "refusing unsafe workspace root";

/// Move a workspace that Brain already set up, and link its old path to it.
fn move_behind_a_link(root: &Path) -> PathBuf {
    let moved = root.with_file_name("moved");
    fs::rename(root, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, root).unwrap();
    moved
}

/// Inode, mode, modification time and content of everything below `root`. A
/// directory's time also shows a file that was created and removed again.
fn tree(root: &Path) -> BTreeMap<PathBuf, (u64, u32, i64, Vec<u8>)> {
    let mut found = BTreeMap::new();
    let mut waiting = vec![root.to_path_buf()];
    while let Some(path) = waiting.pop() {
        let meta = fs::symlink_metadata(&path).unwrap();
        let content = if meta.is_dir() {
            waiting.extend(
                fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
            Vec::new()
        } else if meta.is_symlink() {
            let target = fs::read_link(&path).unwrap();
            target.into_os_string().into_encoded_bytes()
        } else {
            fs::read(&path).unwrap()
        };
        let modified = meta.mtime() * 1_000_000_000 + meta.mtime_nsec();
        found.insert(path, (meta.ino(), meta.mode(), modified, content));
    }
    found
}

fn stamp_as(fixture: &Fixture, version: &str) {
    let path = fixture.xdg_config.join("brain/migrations/version");
    fs::write(path, format!("{version}\n")).unwrap();
}

fn refused(output: &Output, need: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{need}: {stderr}");
    assert!(stderr.contains(REFUSAL), "{need}: {stderr}");
    assert!(stderr.contains(need), "{need}: {stderr}");
    assert!(stderr.contains("Put the real directory"), "{stderr}");
}

#[test]
fn a_linked_root_that_needs_no_write_stays_usable() {
    let fixture = machine_with_a_record();
    let moved = move_behind_a_link(&fixture.work);
    let before = tree(&moved);

    // The same version, and a patch upgrade that reconciles ownership again.
    for recorded in [env!("CARGO_PKG_VERSION"), "0.125.0"] {
        stamp_as(&fixture, recorded);

        succeeded(&fixture.run(&["workspace", "list"]));

        assert_eq!(tree(&moved), before, "{recorded}");
        assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
    }
}

#[test]
fn no_managed_file_is_written_through_a_linked_root() {
    type Change = fn(&Path);

    fn remove(path: &Path) {
        fs::remove_file(path).unwrap();
    }
    fn remove_tree(path: &Path) {
        fs::remove_dir_all(path).unwrap();
    }
    fn restrict(path: &Path) {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    fn empty(path: &Path) {
        fs::write(path, "{}").unwrap();
    }
    fn edit(path: &Path) {
        fs::write(path, "# my own edit\n").unwrap();
    }
    fn reformat(path: &Path) {
        let document: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        fs::write(path, document.to_string()).unwrap();
    }
    fn repeat_the_stop_entry(path: &Path) {
        let mut document: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let entries = document["hooks"]["Stop"].as_array_mut().unwrap();
        entries.push(entries[0].clone());
        let mut bytes = serde_json::to_vec_pretty(&document).unwrap();
        bytes.push(b'\n');
        fs::write(path, bytes).unwrap();
    }
    let changes: [(&str, Change); 12] = [
        (".brain", remove_tree),
        (".claude", remove_tree),
        (".codex", remove_tree),
        (".brain/hooks/agent_session_stop_hook.py", remove),
        (".brain/hooks/pi_brain_extension.ts", restrict),
        (".codex/hooks.json", empty),
        (".codex/hooks.json", reformat),
        (".claude/settings.json", repeat_the_stop_entry),
        (".claude/.settings.json.transaction.lock", remove),
        (STOP_SHIM, remove),
        (STOP_SHIM, edit),
        ("capture", |path| fs::remove_dir(path).unwrap()),
    ];
    for (name, change) in changes {
        let fixture = machine_with_a_record();
        let moved = move_behind_a_link(&fixture.work);
        change(&moved.join(name));
        let before = tree(&moved);

        let output = fixture.run(&["workspace", "list"]);

        refused(&output, &format!("write {name}"));
        assert_eq!(tree(&moved), before, "{name}");
    }
}

#[test]
fn a_linked_root_that_needs_no_write_does_not_stop_the_repair_of_another() {
    for name in [".brain/hooks/agent_session_stop_hook.py", STOP_SHIM] {
        for recorded in [env!("CARGO_PKG_VERSION"), "0.125.0"] {
            let fixture = machine_with_a_record();
            let moved = move_behind_a_link(&fixture.work);
            let before = tree(&moved);
            let missing = fixture.family.join(name);
            let expected = fs::read(&missing).unwrap();
            fs::remove_file(&missing).unwrap();
            stamp_as(&fixture, recorded);

            succeeded(&fixture.run(&["workspace", "list"]));
            // Only the same version runs the step that writes the older names.
            if recorded != env!("CARGO_PKG_VERSION") {
                succeeded(&fixture.run(&["workspace", "list"]));
            }

            assert_eq!(fs::read(&missing).unwrap(), expected, "{name}");
            assert_eq!(tree(&moved), before, "{name} {recorded}");
        }
    }
}

#[test]
fn a_linked_root_that_needs_a_write_stops_the_repair_of_another() {
    let fixture = machine_with_a_record();
    let moved = move_behind_a_link(&fixture.work);
    fs::remove_file(moved.join(STOP_SHIM)).unwrap();
    let missing = fixture.family.join(".brain/hooks").join(HOOKS[0]);
    fs::remove_file(&missing).unwrap();

    let output = fixture.run(&["workspace", "list"]);

    refused(&output, &format!("write {STOP_SHIM}"));
    assert!(!missing.exists(), "every root is checked before any write");
}

#[test]
fn a_registry_upgrade_refuses_even_a_linked_root_that_needs_no_write() {
    let fixture = machine_with_a_record();
    let moved = move_behind_a_link(&fixture.work);
    let before = tree(&moved);
    let registry = fixture.xdg_config.join("brain/env.json");
    let mut document: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
    document["schema_version"] = json!(4);
    let older = serde_json::to_vec_pretty(&document).unwrap();
    fs::write(&registry, &older).unwrap();

    let output = fixture.run(&["workspace", "list"]);

    refused(&output, "upgrade its workspace registry");
    assert_eq!(fs::read(&registry).unwrap(), older);
    assert_eq!(tree(&moved), before);
}

#[test]
fn opencode_leftovers_stay_behind_a_linked_root() {
    let fixture = machine_with_a_record();
    let moved = move_behind_a_link(&fixture.work);
    let plugin = moved.join(".opencode/plugins/brain.js");
    fs::create_dir_all(plugin.parent().unwrap()).unwrap();
    let released = "src/startup_migration/assets/v0_123_1/opencode_brain_plugin.js";
    fs::copy(repository(released), &plugin).unwrap();
    let before = tree(&moved);

    succeeded(&fixture.run(&["workspace", "list"]));

    assert_eq!(tree(&moved), before);
}

/// A workspace that never synced on this machine yet gets no hooks, so the
/// check of the ready workspaces leaves it out. Its in-basket still counts.
#[test]
fn a_linked_root_that_waits_for_its_first_sync_gets_no_in_basket() {
    let fixture = machine_with_a_record();
    let registry = fixture.xdg_config.join("brain/env.json");
    let mut document: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
    let work = fixture.work.to_str().unwrap();
    let records = document["workspaces"].as_object_mut().unwrap();
    let record = records.values_mut().find(|record| record["root"] == work);
    record.unwrap()["env"]["sync"] = json!({
        "enabled": true,
        "protocol": 2,
        "b2_bucket": "fixture",
        "b2_path": "",
        "b2_key_id": "fixture-id",
        "b2_app_key": "fixture-key",
    });
    fs::write(&registry, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    let moved = move_behind_a_link(&fixture.work);
    fs::remove_dir(moved.join("capture")).unwrap();
    let before = tree(&moved);

    succeeded(&fixture.run(&["workspace", "list"]));

    assert_eq!(tree(&moved), before);
}
