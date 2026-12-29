use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::json;

use super::{
    claude_project_dir_command, install_for_home, install_missing_for_home,
    lifecycle_installations, portable_root_command, replace_entry, update_json_file,
    update_json_file_with_temporary,
};

fn configured_command(path: &Path, event: &str) -> String {
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    settings["hooks"][event][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn run_configured(
    root: &Path,
    command: &str,
    env: &[(&str, &std::ffi::OsStr)],
    input: &serde_json::Value,
) -> std::process::Output {
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(command)
        .current_dir(root)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    let _grant = {
        use fs2::FileExt as _;
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let map: std::collections::HashMap<&str, String> = env
            .iter()
            .filter_map(|(k, v)| v.to_str().map(|s| (*k, s.to_owned())))
            .collect();
        if let (Some(ws), Some(actor), Some(channel), Some(frontend)) = (
            map.get("BRAIN_WORKSPACE_ID"),
            map.get("BRAIN_ACTOR_ID"),
            map.get("BRAIN_CHANNEL"),
            map.get("BRAIN_AGENT_KIND"),
        ) {
            let dir = tempfile::TempDir::new().unwrap();
            let bundle = dir.path().join("bundle");
            let lifecycle = bundle.join("lifecycle");
            std::fs::create_dir_all(&lifecycle).unwrap();
            std::fs::set_permissions(&bundle, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::fs::set_permissions(&lifecycle, std::fs::Permissions::from_mode(0o700)).unwrap();
            for name in [
                "agent_session_start_hook.py",
                "agent_session_stop_hook.py",
                "receiver_observation_bridge.py",
            ] {
                let src = root.join(".brain/hooks").join(name);
                if src.is_file() {
                    let _ = std::fs::copy(&src, lifecycle.join(name));
                }
            }
            let lock_path = bundle.join("owner.lock");
            let lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&lock_path)
                .unwrap();
            lock.lock_exclusive().unwrap();
            let meta = std::fs::metadata(&lock_path).unwrap();
            let lock_id = format!("{}:{}", meta.dev(), meta.ino());
            let nonce = "test-configured-hook-nonce";
            let role = if channel == "interactive" {
                "manual"
            } else {
                "receiver"
            };
            let pid = map
                .get("BRAIN_PID")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(4242);
            let mut grant = serde_json::json!({
                "schema_version": 1,
                "launch_nonce": nonce,
                "generation": 1,
                "role": role,
                "owner_lock_id": lock_id,
                "workspace_id": ws,
                "actor_id": actor,
                "channel": channel,
                "frontend": frontend,
                "instance_id": map.get("BRAIN_INSTANCE_ID"),
                "pid": pid,
                "response_id": map.get("BRAIN_RESPONSE_ID"),
            });
            let grant_path = lifecycle.join("grant.json");
            crate::ownership::test_support::own_grant(&lifecycle, &mut grant);
            std::fs::write(&grant_path, serde_json::to_vec(&grant).unwrap()).unwrap();
            std::fs::set_permissions(&grant_path, std::fs::Permissions::from_mode(0o600)).unwrap();
            cmd.env("BRAIN_LIFECYCLE_DIR", &lifecycle)
                .env("BRAIN_LAUNCH_NONCE", nonce);
            Some((dir, lock))
        } else {
            None
        }
    };
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    drop(child.stdin.take());
    child.wait_with_output().unwrap()
}
