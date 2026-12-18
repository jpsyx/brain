
fn pid_run_logs_unchanged(
    pid: u32,
    before: &BTreeMap<PathBuf, RunLogEntry>,
    after: &BTreeMap<PathBuf, RunLogEntry>,
) -> bool {
    pid_run_logs(pid, before) == pid_run_logs(pid, after)
}

#[test]
fn pid_log_observer_detects_same_size_reused_pid_log_mutation() {
    let pid = std::process::id();
    let log_path =
        PathBuf::from(format!("/tmp/2026-08-05T00-00-00__cli__global__p{pid}.log"));
    std::fs::write(&log_path, b"before").expect("seed reused-PID run log");
    let before = run_log_snapshot();

    std::fs::write(&log_path, b"after!").expect("mutate reused-PID run log");
    let after = run_log_snapshot();

    assert!(!pid_run_logs_unchanged(pid, &before, &after));
    let _ = std::fs::remove_file(&log_path);
}

#[path = "../support/compiled_fixture_repo.rs"]
mod compiled_fixture;

fn seed_ready_workspace(home: &Path) {
    let root = home.join("brain");
    let fake_claude = compiled_fixture::repo_fake_bin("claude/claude", "fake-claude");
    let fake_codex = compiled_fixture::repo_fake_bin("codex/fake_codex.sh", "fake-codex");
    let fake_opencode = compiled_fixture::repo_fake_bin("opencode/fake_opencode.sh", "fake-opencode");
    let fake_pi = compiled_fixture::repo_fake_bin("pi/fake_pi.sh", "fake-pi");
    std::fs::create_dir_all(root.join(".config")).expect("workspace config directory");
    std::fs::create_dir_all(home.join(".config/brain")).expect("machine config directory");
    std::fs::write(
        root.join(".config/workspace.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema_version": 1,
            "workspace_id": "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
            "receiver_ingress_id": "91a0cfc2-7427-49d5-a2f1-258f985cd7e5",
            "minimum_brain_version": env!("CARGO_PKG_VERSION")
        }))
        .expect("manifest JSON"),
    )
    .expect("workspace manifest");
    std::fs::write(
        root.join(".config/users.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema_version": 1,
            "users": [{
                "id": "pablo",
                "name": "Pablo",
                "phones": [],
                "emails": [],
                "response_email": null
            }]
        }))
        .expect("users JSON"),
    )
    .expect("portable users");
    std::fs::write(
        home.join(".config/brain/env.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema_version": brain::workspace::REGISTRY_SCHEMA_VERSION,
            "default_workspace": "brain",
            "workspaces": {
                "brain": {
                    "workspace_id": "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
                    "root": root,
                    "aliases": [],
                    "local_user_id": "pablo",
                    "receiver_enabled": true,
                    "env": {
                        "claude_cmd": fake_claude,
                        "codex_cmd": fake_codex,
                        "opencode_cmd": fake_opencode,
                        "pi_cmd": fake_pi
                    }
                }
            }
        }))
        .expect("registry JSON"),
    )
    .expect("machine registry");
    seed_current_migration(home);
    let paths = brain::workspace::WorkspacePaths::new(home, selected_status_workspace());
    if paths.sync_dir().exists() {
        std::fs::remove_dir(paths.sync_dir()).expect("initial publication left no sync state");
    }
}

fn seed_current_migration(home: &Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_brain"))
        .args([
            "__migrate",
            "--from-version",
            env!("CARGO_PKG_VERSION"),
            "--to-version",
            env!("CARGO_PKG_VERSION"),
        ])
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .output()
        .expect("run current migration");
    assert!(output.status.success(), "{output:?}");
}

fn publish_live_process_record(home: &Path, generation: &str) {
    let paths = brain::server::lifecycle::ServerPaths::from_home(home);
    std::fs::create_dir_all(paths.directory()).expect("server state directory");
    std::fs::write(
        paths.process_record(),
        serde_json::to_vec(&serde_json::json!({
            "pid": std::process::id(),
            "port": 8787,
            "generation": generation,
            "started_at": "2026-08-05T12:00:00Z"
        }))
        .expect("process record JSON"),
    )
    .expect("process record");
}
