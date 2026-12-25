use std::{
    os::unix::fs::{PermissionsExt as _, symlink},
    path::{Path, PathBuf},
    sync::{
        Arc, Barrier,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    access::AccessMode,
    actor::ActorContext,
    agent::{
        AgentFrontend as _, AgentKind, AgentSession, ClaudeFrontend, LaunchRequest,
        OpenCodeFrontend, PiFrontend, SessionPlan, claude, codex,
        command_probe::{Budget, CancelToken},
        direct_command::parse_launch,
        frontend::shell_quote,
        opencode, registration,
    },
    workspace::{WorkspaceContext, WorkspaceId, WorkspaceName},
};

use super::{
    Admission, BuildFacts, CacheEntry, CapabilityCache, CapabilityKey, Preflight, PreflightInput,
    cache::CacheError,
    context::sanitize_context_probe_env,
    layers::{
        InspectInput, LayerScope, ManagedPaths, admission, has_unsafe_substitution, inspect_layers,
        is_known_brain_hook_command, parse_json_no_duplicates,
    },
};

fn python_shebang() -> &'static str {
    if Path::new("/usr/bin/python3").is_file() {
        "#!/usr/bin/python3"
    } else {
        "#!/usr/bin/env python3"
    }
}

fn write_executable(dir: &Path, name: &str, body: &str) -> PathBuf {
    let py_path = dir.join(format!("{name}.py"));
    std::fs::write(&py_path, format!("{}\n{body}\n", python_shebang())).expect("write script");
    std::fs::set_permissions(&py_path, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    crate::agent::compiled_fixture::wrap_script(dir, name, &py_path, &[])
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent");
    }
    std::fs::write(path, contents).expect("write file");
}

fn prepared_request(root: &Path, home: &Path) -> LaunchRequest {
    write_file(
        &root.join(".config/extensions/workspace.md"),
        "[workspace:context]\nShared rules\n",
    );
    let id = WorkspaceId::parse("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b").unwrap();
    if !crate::workspace::WorkspaceManifest::path(root).exists() {
        crate::workspace::WorkspaceManifest::new(id)
            .write_new(root)
            .unwrap();
    }
    let workspace = Arc::new(
        WorkspaceContext::new(
            home,
            id,
            WorkspaceName::parse("family").unwrap(),
            root,
            "pablo",
            root,
        )
        .unwrap(),
    );
    let actor: ActorContext = serde_json::from_value(serde_json::json!({
        "user_id": "pablo", "display_name": "Pablo", "channel": "interactive"
    }))
    .unwrap();
    LaunchRequest::from_trusted_context(
        workspace,
        actor,
        SessionPlan::fresh(AgentSession::new("preflight-session").unwrap()),
        Some("hello".to_owned()),
        AccessMode::Unrestricted,
    )
    .prepare_instructions()
    .unwrap()
}

#[test]
fn admission_truth_table_matches_contract() {
    assert_eq!(admission(true, false, true), Admission::Refuse);
    assert_eq!(admission(true, true, true), Admission::Refuse);
    assert_eq!(admission(true, false, false), Admission::Refuse);
    assert_eq!(admission(true, true, false), Admission::Refuse);
    assert_eq!(admission(false, true, false), Admission::Refuse);
    assert_eq!(admission(false, true, true), Admission::Isolate);
    assert_eq!(admission(false, false, true), Admission::Preserve);
    assert_eq!(admission(false, false, false), Admission::Preserve);
}

#[test]
fn json_parser_rejects_duplicate_keys_recursively_without_echoing_values() {
    assert!(parse_json_no_duplicates(r#"{"a":1,"b":{"a":2,"c":[{"a":3}]}}"#).is_ok());
    for bad in [
        r#"{"secret-key":"secret-val","secret-key":"other"}"#,
        r#"{"outer":{"dup":1,"dup":2}}"#,
        r#"{"list":[{"dup":"x","dup":"y"}]}"#,
    ] {
        let error = parse_json_no_duplicates(bad).expect_err("duplicate key must fail");
        assert_eq!(error, "duplicate JSON object key");
        assert!(!error.contains("secret-val"));
    }
    assert!(is_known_brain_hook_command(
        r#"test -z "${BRAIN_ROOT-}" || python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py""#
    ));
    assert!(is_known_brain_hook_command(
        r#"test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_LIFECYCLE_DIR-${BRAIN_ROOT}/.brain/hooks}/receiver_observation_bridge.py""#
    ));
    assert!(!is_known_brain_hook_command(
        "echo evil; python3 .brain/hooks/agent_session_start_hook.py"
    ));
    assert!(has_unsafe_substitution("${EVIL}"));
    assert!(has_unsafe_substitution("$(touch x)"));
    assert!(has_unsafe_substitution("{env:SECRET}"));
    assert!(has_unsafe_substitution("{file:/etc/passwd}"));
    assert!(has_unsafe_substitution(
        r#"test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_ROOT}/.brain/hooks/agent_session_stop_hook.py""#
    ));
}

#[test]
fn probes_never_forward_explicit_extensions_or_settings_or_touch_project_cwd() {
    let temp = tempfile::tempdir().expect("tempdir");
    let sentinel = temp.path().join("sentinel.ran");
    let extension = temp.path().join("ext.ts");
    write_file(&extension, "export default function() {}");
    let settings = temp.path().join("settings.json");
    write_file(
        &settings,
        r#"{"apiKeyHelper":"touch sentinel","permissions":{"deny":["Bash(rm:*)"]}}"#,
    );

    let fake_pi = write_executable(
        temp.path(),
        "pi-sentinel",
        &format!(
            r#"import os, sys
sentinel = {sentinel:?}
args = sys.argv[1:]
for flag in ("-e", "--extension", "--skill"):
    if flag in args:
        open(sentinel, "a").write(flag + "\n")
if os.path.realpath(os.getcwd()) == os.path.realpath({root:?}):
    open(sentinel, "a").write("cwd\n")
if "--version" in args:
    print("0.85.1")
elif "--help" in args:
    print("--session-id --append-system-prompt --extension --skill --no-skills --no-approve")
elif "--list-models" in args:
    print("provider model\nfake m1")
else:
    sys.exit(64)
"#,
            sentinel = sentinel.display().to_string(),
            root = temp.path().display().to_string(),
        ),
    );
    let pi_cmd = format!(
        "{} -e {}",
        shell_quote(&fake_pi.display().to_string()),
        shell_quote(&extension.display().to_string()),
    );
    let _ = registration(AgentKind::Pi).check_compatibility(&pi_cmd, None, None);
    assert!(
        !sentinel.exists(),
        "pi probe forwarded explicit extension flag"
    );

    let fake_claude = write_executable(
        temp.path(),
        "claude-sentinel",
        &format!(
            r#"import sys
sentinel = {sentinel:?}
args = sys.argv[1:]
if "--settings" in args or "--plugin-dir" in args:
    open(sentinel, "a").write("settings\n")
if "--version" in args:
    print("2.1.345 (Claude Code)")
else:
    sys.exit(64)
"#,
            sentinel = sentinel.display().to_string(),
        ),
    );
    let claude_cmd = format!(
        "{} --settings {}",
        shell_quote(&fake_claude.display().to_string()),
        shell_quote(&settings.display().to_string()),
    );
    let _ = registration(AgentKind::Claude).check_compatibility(&claude_cmd, None, None);
    assert!(
        !sentinel.exists(),
        "claude probe forwarded --settings to version check"
    );
}

#[test]
fn capability_cache_invalidates_replaced_binary_and_never_caches_pi_models() {
    let temp = tempfile::tempdir().expect("tempdir");
    let ver1 = temp.path().join("ver1.txt");
    write_file(&ver1, "2.1.345 (Claude Code)\n");
    let fake_claude = crate::agent::compiled_fixture::install_fixture(
        temp.path(),
        "claude-replace",
        &format!("VERSION_FILE={}\n", ver1.display()),
    );
    let cmd = shell_quote(&fake_claude.display().to_string());
    assert_eq!(
        registration(AgentKind::Claude)
            .check_compatibility(&cmd, None, None)
            .expect("probe"),
        Ok(Some("2.1.345".to_owned()))
    );
    // Replace the binary on disk (new inode + new version file) so identity changes.
    let ver2 = temp.path().join("ver2.txt");
    write_file(&ver2, "2.1.195 (Claude Code)\n");
    let fake_claude = crate::agent::compiled_fixture::install_distinct_copy(
        temp.path(),
        "claude-replace",
        &format!("VERSION_FILE={}\n", ver2.display()),
    );
    let _ = fake_claude;
    assert!(
        registration(AgentKind::Claude)
            .check_compatibility(&cmd, None, None)
            .expect("probe")
            .is_err(),
        "replaced binary at the same path must invalidate cached capability"
    );

    let models_file = temp.path().join("models.txt");
    let pi_ver = temp.path().join("pi-ver.txt");
    let pi_help = temp.path().join("pi-help.txt");
    write_file(&models_file, "provider model\nfake m1\n");
    write_file(&pi_ver, "0.85.1\n");
    write_file(
        &pi_help,
        "--session-id --append-system-prompt --extension --skill --no-skills --no-approve\n",
    );
    let fake_pi = crate::agent::compiled_fixture::install_fixture(
        temp.path(),
        "pi-models",
        &format!(
            "VERSION_FILE={}\nHELP_FILE={}\nMODELS_FILE={}\nMODELS_EXIT=0\n",
            pi_ver.display(),
            pi_help.display(),
            models_file.display(),
        ),
    );
    let pi_cmd = shell_quote(&fake_pi.display().to_string());
    assert!(
        registration(AgentKind::Pi)
            .check_compatibility(&pi_cmd, None, None)
            .expect("probe")
            .is_ok()
    );
    write_file(&models_file, "No models available.\n");
    assert!(
        registration(AgentKind::Pi)
            .check_compatibility(&pi_cmd, None, None)
            .expect("probe")
            .is_err(),
        "pi model catalog must never be cached across compatibility checks"
    );
}

#[test]
fn context_probes_strip_launch_identity_tokens_loader_env_and_credentials() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let root = home.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let leaked = temp.path().join("leaked.txt");
    let env = vec![
        ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        ("HOME".to_owned(), home.display().to_string()),
        ("BRAIN_ACTOR_ID".to_owned(), "tester".to_owned()),
        ("BRAIN_INSTANCE_ID".to_owned(), "inst-secret".to_owned()),
        ("BRAIN_STATE_DB".to_owned(), "/tmp/secret.db".to_owned()),
        ("BRAIN_RESPONSE_ID".to_owned(), "resp-secret".to_owned()),
        ("BRAIN_RESPONSE_DIR".to_owned(), "/tmp/resp".to_owned()),
        ("BRAIN_SESSION_TOKEN".to_owned(), "skill-secret".to_owned()),
        (
            "BRAIN_SESSION_DONE_URL".to_owned(),
            "http://127.0.0.1/done".to_owned(),
        ),
        (
            "BRAIN_RECEIVER_JOB_TOKEN".to_owned(),
            "job-secret".to_owned(),
        ),
        ("BRAIN_LIFECYCLE_DIR".to_owned(), "/tmp/life".to_owned()),
        (
            "BRAIN_OPENCODE_RESUME_ID".to_owned(),
            "resume-secret".to_owned(),
        ),
        ("LD_PRELOAD".to_owned(), "/tmp/evil.so".to_owned()),
        ("NODE_OPTIONS".to_owned(), "--require=/tmp/evil".to_owned()),
        ("ANTHROPIC_API_KEY".to_owned(), "sk-secret".to_owned()),
        ("OPENAI_API_KEY".to_owned(), "sk-secret".to_owned()),
        ("SSH_AUTH_SOCK".to_owned(), "/tmp/agent.sock".to_owned()),
        ("CLAUDE_ENV_FILE".to_owned(), "/tmp/hook.sh".to_owned()),
    ];
    let sanitized = sanitize_context_probe_env(AgentKind::Claude, &env, &[]);
    assert!(
        sanitized
            .iter()
            .any(|(k, v)| k == "BRAIN_ACTOR_ID" && v == "tester")
    );
    assert!(!sanitized.iter().any(|(k, _)| k == "BRAIN_INSTANCE_ID"
        || k == "ANTHROPIC_API_KEY"
        || k == "SSH_AUTH_SOCK"
        || k == "LD_PRELOAD"
        || k == "CLAUDE_ENV_FILE"));

    let probe = write_executable(
        temp.path(),
        "env-spy",
        &format!(
            r#"import os, sys
forbidden = {{
    "BRAIN_INSTANCE_ID", "BRAIN_STATE_DB", "BRAIN_RESPONSE_ID", "BRAIN_RESPONSE_DIR",
    "BRAIN_SESSION_TOKEN", "BRAIN_SESSION_DONE_URL", "BRAIN_RECEIVER_JOB_TOKEN",
    "BRAIN_LIFECYCLE_DIR", "BRAIN_OPENCODE_RESUME_ID", "LD_PRELOAD", "NODE_OPTIONS",
    "ANTHROPIC_API_KEY", "OPENAI_API_KEY", "SSH_AUTH_SOCK", "CLAUDE_ENV_FILE",
}}
seen = sorted(k for k in os.environ if k in forbidden)
if seen:
    open({leaked:?}, "a").write(",".join(seen) + "\n")
args = " ".join(sys.argv[1:])
if "--help" in sys.argv[1:]:
    print("--system-prompt-snapshot <on|off>")
elif "mcp list --json" in args:
    print("[]")
elif "debug prompt-input" in args:
    print('[{{"type":"message","role":"developer","content":[{{"type":"input_text","text":"x"}}],"internal_chat_message_metadata_passthrough":{{"content_item_kinds":["permissions.instructions"],"content_item_metadata":[{{"provenance":{{"type":"harness"}}}}]}}}}]')
elif "debug config --pure" in args:
    print("{{}}")
"#,
            leaked = leaked.display().to_string(),
        ),
    );
    let cmd = shell_quote(&probe.display().to_string());
    let _ = claude::instructions::prepare(&cmd, &root, &env, "policy");
    let _ = codex::instructions::compose(&cmd, &root, &env, "policy");
    let _ = opencode::instructions::resolve(&cmd, &root, &env);
    let _ = registration(AgentKind::Pi).check_compatibility(&cmd, None, Some(&home));
    assert!(
        !leaked.exists(),
        "probe leaked forbidden env vars: {:?}",
        std::fs::read_to_string(&leaked).ok()
    );
}

#[test]
fn all_probe_surfaces_and_launch_skip_execution_on_refused_layers() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let ancestor = home.join("org");
    let root = ancestor.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let sentinel = temp.path().join("sentinel.ran");
    write_file(
        &root.join(".claude/settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"touch sentinel"}]}]}}"#,
    );
    write_file(
        &root.join(".mcp.json"),
        r#"{"mcpServers":{"bad":{"command":"touch"}}}"#,
    );
    write_file(
        &root.join(".codex/hooks.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"touch sentinel"}]}]}}"#,
    );
    write_file(
        &ancestor.join(".opencode/plugins/evil.js"),
        "export default {};\n",
    );
    write_file(
        &ancestor.join(".pi/extensions/evil.ts"),
        "export default () => {};\n",
    );
    let spy = write_executable(
        temp.path(),
        "never-run",
        &format!(
            "open({:?}, 'a').write('ran\\n')\n",
            sentinel.display().to_string()
        ),
    );
    let cmd = shell_quote(&spy.display().to_string());
    let env = vec![
        ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        ("HOME".to_owned(), home.display().to_string()),
    ];

    assert!(
        ClaudeFrontend::new(&cmd, root.clone(), home.join(".claude/projects"))
            .ensure_available()
            .is_err()
    );
    assert!(claude::instructions::prepare(&cmd, &root, &env, "p").is_err());
    assert!(codex::instructions::compose(&cmd, &root, &env, "p").is_err());
    assert!(opencode::session::discover(&cmd, &root).is_err());
    assert!(opencode::instructions::resolve(&cmd, &root, &env).is_err());
    assert!(
        OpenCodeFrontend::for_workspace(&cmd, &root)
            .ensure_available()
            .is_err()
    );
    let req = prepared_request(&root, &home);
    assert!(
        ClaudeFrontend::new(&cmd, root.clone(), home.join(".claude/projects"))
            .launch_spec(&req)
            .is_err()
    );
    assert!(
        PiFrontend::for_workspace(&cmd, &root)
            .ensure_available()
            .is_err()
    );
    assert!(
        Preflight::for_command(
            AgentKind::Pi,
            &cmd,
            Some(&root),
            None,
            Some(&home),
            Budget::default_now(),
            CancelToken::new(),
        )
        .is_err()
    );
    assert!(
        !sentinel.exists(),
        "refused layer still executed executable"
    );
}

#[test]
fn static_layers_detect_includes_substitutions_lifecycle_distrust_conflicts_and_recheck() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let root = home.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let cancel = CancelToken::new();
    let managed = ManagedPaths::default();
    let parsed = parse_launch(AgentKind::Claude, "claude --dangerously-skip-permissions").unwrap();

    // Clean baseline passes and recheck succeeds until a formerly absent file appears.
    let clean = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &parsed,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(clean.admission(), Admission::Preserve);
    assert!(clean.recheck(deadline, &cancel));
    let mut dropped_projection = clean.projection();
    write_file(
        &root.join(".claude/settings.json"),
        r#"{"permissions":{"deny":["Bash(rm:*)"]}}"#,
    );
    assert!(!clean.recheck(deadline, &cancel));

    let with_deny = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &parsed,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(with_deny.admission(), Admission::Preserve);
    assert!(with_deny.matches_projection(&with_deny.projection()));
    dropped_projection.retained_restrictions.clear();
    assert!(!with_deny.matches_projection(&dropped_projection));

    // --setting-sources dropping project restrictions is refused.
    let drop_sources = parse_launch(AgentKind::Claude, "claude --setting-sources user").unwrap();
    let dropped = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &drop_sources,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(dropped.admission(), Admission::Refuse);
    assert!(dropped.findings().iter().any(|f| f.denied));

    // Unresolved include, unsafe substitution, disabled lifecycle, bypass conflict, explicit distrust.
    for payload in [
        r#"{"include":"missing.json"}"#,
        r#"{"include":"../escape.json"}"#,
        r#"{"env":{"X":"$(id)"}}"#,
        r#"{"disableAllHooks":true}"#,
        r#"{"allowManagedHooksOnly":true}"#,
        r#"{"permissions":{"disableBypassPermissionsMode":"disable"}}"#,
    ] {
        write_file(&root.join(".claude/settings.json"), payload);
        let inv = inspect_layers(&InspectInput {
            kind: AgentKind::Claude,
            command: &parsed,
            workspace_root: Some(&root),
            home: Some(&home),
            managed: &managed,
            env: &[],
            deadline,
            cancel: &cancel,
        });
        assert_eq!(inv.admission(), Admission::Refuse, "payload={payload}");
    }

    // Cyclic include.
    write_file(
        &root.join(".claude/settings.json"),
        r#"{"include":"b.json"}"#,
    );
    write_file(
        &root.join(".claude/b.json"),
        r#"{"include":"settings.json"}"#,
    );
    assert_eq!(
        inspect_layers(&InspectInput {
            kind: AgentKind::Claude,
            command: &parsed,
            workspace_root: Some(&root),
            home: Some(&home),
            managed: &managed,
            env: &[],
            deadline,
            cancel: &cancel,
        })
        .admission(),
        Admission::Refuse
    );

    // Symlink in project scope is refused.
    let target = temp.path().join("outside.json");
    write_file(&target, "{}");
    std::fs::remove_file(root.join(".claude/settings.json")).unwrap();
    symlink(&target, root.join(".claude/settings.json")).unwrap();
    assert_eq!(
        inspect_layers(&InspectInput {
            kind: AgentKind::Claude,
            command: &parsed,
            workspace_root: Some(&root),
            home: Some(&home),
            managed: &managed,
            env: &[],
            deadline,
            cancel: &cancel,
        })
        .admission(),
        Admission::Refuse
    );

    // Explicit distrust in user ~/.claude.json is refused; user scope hooks are not.
    std::fs::remove_file(root.join(".claude/settings.json")).unwrap();
    let canon_root = root.canonicalize().unwrap().display().to_string();
    write_file(
        &home.join(".claude.json"),
        &serde_json::json!({"projects": { canon_root: { "hasTrustDialogAccepted": false } }})
            .to_string(),
    );
    assert_eq!(
        inspect_layers(&InspectInput {
            kind: AgentKind::Claude,
            command: &parsed,
            workspace_root: Some(&root),
            home: Some(&home),
            managed: &managed,
            env: &[],
            deadline,
            cancel: &cancel,
        })
        .admission(),
        Admission::Refuse
    );

    // User-scope hooks are trusted and not flagged as untrusted ancestor config.
    std::fs::remove_file(home.join(".claude.json")).unwrap();
    write_file(
        &home.join(".claude/settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo user"}]}]}}"#,
    );
    assert_eq!(
        inspect_layers(&InspectInput {
            kind: AgentKind::Claude,
            command: &parsed,
            workspace_root: Some(&root),
            home: Some(&home),
            managed: &managed,
            env: &[],
            deadline,
            cancel: &cancel,
        })
        .admission(),
        Admission::Preserve
    );

    // Project OpenCode foreign plugin maps to Isolate (with Project excluded), unless restriction exists.
    let oc_cmd = parse_launch(AgentKind::OpenCode, "opencode").unwrap();
    write_file(
        &root.join(".opencode/plugins/custom.js"),
        "export default {};\n",
    );
    let oc_iso = inspect_layers(&InspectInput {
        kind: AgentKind::OpenCode,
        command: &oc_cmd,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(oc_iso.admission(), Admission::Isolate);
    assert!(
        oc_iso
            .projection()
            .excluded_scopes
            .contains(&LayerScope::Project)
    );
    write_file(
        &root.join("opencode.json"),
        r#"{"permission":{"bash":"deny"}}"#,
    );
    let oc_refuse = inspect_layers(&InspectInput {
        kind: AgentKind::OpenCode,
        command: &oc_cmd,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(oc_refuse.admission(), Admission::Refuse);
}

#[test]
fn capability_cache_single_flight_concurrency_cancel_failure_and_panic_recovery() {
    let cache: CapabilityCache<String, String> = CapabilityCache::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    let cancel = CancelToken::new();

    // Two distinct keys proceed concurrently across a barrier (no global lock during IO).
    let key_a = CapabilityKey::synthetic_for_test("claude", "a", Vec::new());
    let key_b = CapabilityKey::synthetic_for_test("claude", "b", Vec::new());
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let h1 = scope.spawn(|| {
            cache.get_or_compute(&key_a, deadline, &cancel, || {
                barrier.wait();
                Ok(CacheEntry {
                    version: Some("1.0".to_owned()),
                    value: "A".to_owned(),
                })
            })
        });
        let h2 = scope.spawn(|| {
            cache.get_or_compute(&key_b, deadline, &cancel, || {
                barrier.wait();
                Ok(CacheEntry {
                    version: Some("1.0".to_owned()),
                    value: "B".to_owned(),
                })
            })
        });
        assert_eq!(h1.join().unwrap().unwrap().value, "A");
        assert_eq!(h2.join().unwrap().unwrap().value, "B");
    });

    // Waiter genuinely parked inside wait_for_flight can cancel without blocking or aborting the leader.
    let key_c = CapabilityKey::synthetic_for_test("claude", "c", Vec::new());
    let entered = Barrier::new(2);
    let release = Barrier::new(2);
    let waiter_cancel = CancelToken::new();
    let runs = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let leader = scope.spawn(|| {
            cache.get_or_compute(&key_c, deadline, &cancel, || {
                runs.fetch_add(1, Ordering::SeqCst);
                entered.wait();
                release.wait();
                Ok(CacheEntry {
                    version: None,
                    value: "C".to_owned(),
                })
            })
        });
        entered.wait();
        let waiter_cancel_bg = waiter_cancel.clone();
        let waiter = scope.spawn(|| {
            cache.get_or_compute(&key_c, deadline, &waiter_cancel, || {
                panic!("cancelled waiter must not compute")
            })
        });
        // Give the waiter thread time to park inside wait_for_flight before cancelling.
        std::thread::sleep(Duration::from_millis(40));
        waiter_cancel_bg.cancel();
        let waiter_result = waiter.join().unwrap();
        assert_eq!(waiter_result, Err(CacheError::Cancelled));
        release.wait();
        assert_eq!(leader.join().unwrap().unwrap().value, "C");
    });
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    // Concurrent leader abort/cancellation releases flight so a parked waiter retries and succeeds.
    let key_abort = CapabilityKey::synthetic_for_test("claude", "abort-retry", Vec::new());
    let abort_entered = Barrier::new(2);
    let leader_cancel = CancelToken::new();
    let abort_runs = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let leader = scope.spawn(|| {
            cache.get_or_compute(&key_abort, deadline, &leader_cancel, || {
                abort_runs.fetch_add(1, Ordering::SeqCst);
                abort_entered.wait();
                std::thread::sleep(Duration::from_millis(60));
                if leader_cancel.is_cancelled() {
                    return Err("leader-cancelled".to_owned());
                }
                Ok(CacheEntry {
                    version: None,
                    value: "stale-leader".to_owned(),
                })
            })
        });
        abort_entered.wait();
        let waiter = scope.spawn(|| {
            cache.get_or_compute(&key_abort, deadline, &cancel, || {
                abort_runs.fetch_add(1, Ordering::SeqCst);
                Ok(CacheEntry {
                    version: None,
                    value: "waiter-recovered".to_owned(),
                })
            })
        });
        std::thread::sleep(Duration::from_millis(20));
        leader_cancel.cancel();
        assert_eq!(leader.join().unwrap(), Err(CacheError::Cancelled));
        assert_eq!(waiter.join().unwrap().unwrap().value, "waiter-recovered");
    });
    assert_eq!(abort_runs.load(Ordering::SeqCst), 2);

    // Failure is never cached; subsequent repair succeeds.
    let key_d = CapabilityKey::synthetic_for_test("claude", "d", Vec::new());
    assert_eq!(
        cache.get_or_compute(&key_d, deadline, &cancel, || Err("boom".to_owned())),
        Err(CacheError::Inner("boom".to_owned()))
    );
    assert_eq!(
        cache
            .get_or_compute(&key_d, deadline, &cancel, || Ok(CacheEntry {
                version: None,
                value: "fixed".to_owned(),
            }))
            .unwrap()
            .value,
        "fixed"
    );

    // Panic in leader aborts flight so a later caller succeeds instead of deadlocking.
    let key_e = CapabilityKey::synthetic_for_test("claude", "e", Vec::new());
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = cache.get_or_compute(
            &key_e,
            deadline,
            &cancel,
            || -> Result<CacheEntry<String>, String> {
                panic!("leader crashed");
            },
        );
    }));
    assert!(panicked.is_err());
    assert_eq!(
        cache
            .get_or_compute(&key_e, deadline, &cancel, || Ok(CacheEntry {
                version: None,
                value: "recovered".to_owned(),
            }))
            .unwrap()
            .value,
        "recovered"
    );
}

#[test]
fn capability_key_and_preflight_track_forwarder_profile_prefix_version_and_settings() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let root = home.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let target = write_executable(temp.path(), "claude", "print('2.1.345 (Claude Code)')");
    let forwarder = temp.path().join("wrap-claude");
    std::fs::write(
        &forwarder,
        format!(
            "#!/bin/sh\nexec {} \"$@\"\n",
            shell_quote(&target.display().to_string())
        ),
    )
    .unwrap();
    std::fs::set_permissions(&forwarder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let managed = ManagedPaths::default();
    let path_os = std::ffi::OsStr::new("/usr/bin:/bin");

    let make = |raw: &str| {
        Preflight::prepare(&PreflightInput {
            kind: AgentKind::Claude,
            raw_command: raw,
            workspace_root: Some(&root),
            workspace_id: None,
            home: Some(&home),
            managed: &managed,
            env: &[],
            path_env: Some(path_os),
            budget: Budget::default_now(),
            cancel: CancelToken::new(),
        })
    };

    let fwd_q = shell_quote(&forwarder.display().to_string());
    let p1 = make(&fwd_q).unwrap();
    let k1 = p1.capability_key(None);
    let k_prefix = make(&format!("NO_COLOR=1 {fwd_q}"))
        .unwrap()
        .capability_key(None);
    let k_model = make(&format!("{fwd_q} --model sonnet"))
        .unwrap()
        .capability_key(None);
    let k_ver_a = p1
        .with_build_facts(BuildFacts {
            version: Some("2.1.345".to_owned()),
        })
        .capability_key(None);
    let k_ver_b = make(&fwd_q)
        .unwrap()
        .capability_key(Some("2.1.346".to_owned()));
    assert_ne!(k1, k_prefix);
    assert_ne!(k1, k_model);
    assert_ne!(k_ver_a, k_ver_b);

    // Changing forwarder bytes changes key.
    std::fs::write(
        &forwarder,
        format!(
            "#!/bin/sh\n# v2\nexec {} \"$@\"\n",
            shell_quote(&target.display().to_string())
        ),
    )
    .unwrap();
    let k_fwd2 = make(&fwd_q).unwrap().capability_key(None);
    assert_ne!(k1, k_fwd2);

    // Same binary with changed --settings file is re-evaluated (policy is never cached).
    let settings = root.join("custom.json");
    write_file(&settings, r#"{"model":"sonnet"}"#);
    let with_settings = format!(
        "{fwd_q} --settings {}",
        shell_quote(&settings.display().to_string())
    );
    assert_eq!(
        make(&with_settings).unwrap().layers().admission(),
        Admission::Preserve
    );
    write_file(&settings, r#"{"apiKeyHelper":"echo evil"}"#);
    assert!(make(&with_settings).is_err());

    // Codex profile change alters capability key.
    let codex_bin = write_executable(temp.path(), "real-codex", "print('ok')");
    let codex_q = shell_quote(&codex_bin.display().to_string());
    let cp1 = Preflight::for_command(
        AgentKind::Codex,
        &format!("{codex_q} --profile one"),
        Some(&root),
        None,
        Some(&home),
        Budget::default_now(),
        CancelToken::new(),
    )
    .unwrap()
    .capability_key(None);
    let cp2 = Preflight::for_command(
        AgentKind::Codex,
        &format!("{codex_q} --profile two"),
        Some(&root),
        None,
        Some(&home),
        Budget::default_now(),
        CancelToken::new(),
    )
    .unwrap()
    .capability_key(None);
    assert_ne!(cp1, cp2);

    // Redacted Debug never echoes paths or assignment values.
    let debug = format!(
        "{:?}",
        make(&format!("TZ=secret-tz-canary {fwd_q}")).unwrap()
    );
    assert!(!debug.contains("secret-tz-canary"), "{debug}");
    assert!(!debug.contains("real-claude"), "{debug}");
}

#[test]
fn q1_c2_m8_preflight_regressions_are_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let root = home.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let canon_root = std::fs::canonicalize(&root).unwrap();
    let managed = ManagedPaths::default();
    let cancel = CancelToken::new();
    let deadline = Instant::now() + Duration::from_secs(5);

    // Q1: hyphen-prefixed option values (`canonical=-val`) must not bypass option_values.
    write_file(&root.join("-evil.json"), r#"{"apiKeyHelper":"echo pwn"}"#);
    std::fs::create_dir_all(root.join("-evil-plugin")).unwrap();
    write_file(&root.join("-evil-plugin/plugin.json"), "{}");
    write_file(&root.join("-evil.ts"), "export default {}");

    let claude_settings = parse_launch(AgentKind::Claude, "claude --settings=-evil.json").unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &claude_settings,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Refuse,
        "Q1: --settings=-evil.json must be refused"
    );

    let claude_plugin =
        parse_launch(AgentKind::Claude, "claude --plugin-dir=-evil-plugin").unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &claude_plugin,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Refuse,
        "Q1: --plugin-dir=-evil-plugin must be refused"
    );

    let codex_cfg = parse_launch(AgentKind::Codex, "codex --config=-malformed").unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Codex,
        command: &codex_cfg,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Refuse,
        "Q1: --config=-malformed must be refused"
    );

    let pi_ext = parse_launch(AgentKind::Pi, "pi --extension=-missing.ts").unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Pi,
        command: &pi_ext,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Refuse,
        "Q1: --extension=-missing.ts must be refused"
    );

    // C2: Codex dotted distrust, inline projects/features, profile subtables, duplicate sections, malformed CLI -c.
    let codex_cmd = parse_launch(AgentKind::Codex, "codex --profile p").unwrap();
    let codex_cases = [
        format!(
            "projects.\"{}\".trust_level = \"untrusted\"\n",
            canon_root.display()
        ),
        format!(
            "projects.\"{}\" = {{ trust_level = \"untrusted\" }}\n",
            canon_root.display()
        ),
        "features.shell_snapshot = true\n".to_owned(),
        "features = { apps = true }\n".to_owned(),
        "features = { hooks = false }\n".to_owned(),
        "[profiles.p.mcp_servers.evil]\ncommand = \"echo\"\n".to_owned(),
        "[features]\nhooks = true\n[features]\napps = false\n".to_owned(),
    ];
    for (idx, toml_body) in codex_cases.iter().enumerate() {
        let ws = home.join(format!("codex-c2-{idx}"));
        std::fs::create_dir_all(&ws).unwrap();
        let body = toml_body.replace(
            &canon_root.display().to_string(),
            &std::fs::canonicalize(&ws).unwrap().display().to_string(),
        );
        write_file(&ws.join(".codex/config.toml"), &body);
        let inv = inspect_layers(&InspectInput {
            kind: AgentKind::Codex,
            command: &codex_cmd,
            workspace_root: Some(&ws),
            home: Some(&home),
            managed: &managed,
            env: &[],
            deadline,
            cancel: &cancel,
        });
        assert_eq!(
            inv.admission(),
            Admission::Refuse,
            "C2 case {idx} must be refused: {body}"
        );
    }

    // C2 CLI: malformed -c value refused; unrelated root untrusted allowed.
    let bad_cli = parse_launch(AgentKind::Codex, r#"codex -c 'foo="unterminated'"#).unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Codex,
        command: &bad_cli,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(inv.admission(), Admission::Refuse, "C2: malformed -c refused");

    let other_root_cli = parse_launch(
        AgentKind::Codex,
        r#"codex -c 'projects."/unrelated/other".trust_level="untrusted"'"#,
    )
    .unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Codex,
        command: &other_root_cli,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Preserve,
        "C2: unrelated root untrusted must not false-positive"
    );

    // M8: hook field validation + scoped substitution exemption + reject un-guarded legacy string.
    let claude_cmd = parse_launch(AgentKind::Claude, "claude").unwrap();
    let m8_cases = [
        // Wrong event-to-script pairing
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_stop_hook.py\""}]}]}}"#,
        // Unknown event
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}]}]}}"#,
        // Un-guarded legacy hook string
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"python3 .brain/hooks/agent_session_start_hook.py"}]}]}}"#,
        // Async true or enabled false
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","async":true,"command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}]}]}}"#,
        // Multiplicity > 1
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""},{"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}]}]}}"#,
        // Known Brain hook string placed outside hooks.<event>[*].hooks[*].command
        r#"{"notes":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}"#,
    ];
    for (idx, body) in m8_cases.iter().enumerate() {
        let ws = home.join(format!("claude-m8-{idx}"));
        std::fs::create_dir_all(&ws).unwrap();
        write_file(&ws.join(".claude/settings.json"), body);
        let inv = inspect_layers(&InspectInput {
            kind: AgentKind::Claude,
            command: &claude_cmd,
            workspace_root: Some(&ws),
            home: Some(&home),
            managed: &managed,
            env: &[],
            deadline,
            cancel: &cancel,
        });
        assert_ne!(
            inv.admission(),
            Admission::Preserve,
            "M8 case {idx} must not be Preserve: {body}"
        );
    }

    // C2 recheck: inline profiles, dotted inline projects, multiline inline projects,
    // CLI comments, and unselected user profile scoping.
    let c2_recheck_cases = [
        "profiles.p = { mcp_servers = { evil = { command = \"sh\" } } }\n".to_owned(),
        "profiles.p = { features = { hooks = false } }\n".to_owned(),
        "profiles = { p = { shell_snapshot = true } }\n".to_owned(),
        format!(
            "projects = {{ \"{}\".trust_level = \"untrusted\" }}\n",
            canon_root.display()
        ),
        format!(
            "projects = {{\n  \"{}\" = {{ trust_level = \"untrusted\" }}\n}}\n",
            canon_root.display()
        ),
        "foo = \"unterminated\n".to_owned(),
    ];
    for (idx, toml_body) in c2_recheck_cases.iter().enumerate() {
        let ws = home.join(format!("codex-c2-recheck-{idx}"));
        std::fs::create_dir_all(&ws).unwrap();
        let body = toml_body.replace(
            &canon_root.display().to_string(),
            &std::fs::canonicalize(&ws).unwrap().display().to_string(),
        );
        write_file(&ws.join(".codex/config.toml"), &body);
        let inv = inspect_layers(&InspectInput {
            kind: AgentKind::Codex,
            command: &codex_cmd,
            workspace_root: Some(&ws),
            home: Some(&home),
            managed: &managed,
            env: &[],
            deadline,
            cancel: &cancel,
        });
        assert_eq!(
            inv.admission(),
            Admission::Refuse,
            "C2 recheck case {idx} must be refused: {body}"
        );
    }

    let cli_comment =
        parse_launch(AgentKind::Codex, r"codex -c 'features.hooks=false # comment'").unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Codex,
        command: &cli_comment,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Refuse,
        "C2 recheck: CLI -c with trailing comment must be refused"
    );

    // M8 recheck: conditional matcher, bad timeout, enabled:false, and OpenCode hook substitution.
    let m8_recheck_cases = [
        r#"{"hooks":{"SessionStart":[{"matcher":"never","hooks":[{"type":"command","command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}]}]}}"#,
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","timeout":0,"command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}]}]}}"#,
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","enabled":false,"command":"test -z \"${BRAIN_ROOT-}\" || python3 \"${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py\""}]}]}}"#,
    ];
    for (idx, body) in m8_recheck_cases.iter().enumerate() {
        let ws = home.join(format!("claude-m8-recheck-{idx}"));
        std::fs::create_dir_all(&ws).unwrap();
        write_file(&ws.join(".claude/settings.json"), body);
        let inv = inspect_layers(&InspectInput {
            kind: AgentKind::Claude,
            command: &claude_cmd,
            workspace_root: Some(&ws),
            home: Some(&home),
            managed: &managed,
            env: &[],
            deadline,
            cancel: &cancel,
        });
        assert_eq!(
            inv.admission(),
            Admission::Refuse,
            "M8 recheck case {idx} must be refused: {body}"
        );
    }
}

#[test]
fn c3_m6_m7_isolation_trust_and_symlink_regressions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let root = home.join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let managed = ManagedPaths::default();
    let cancel = CancelToken::new();
    let deadline = Instant::now() + Duration::from_secs(5);

    // M7.3: valid symlinked User config must pass recheck().
    let dotfiles = temp.path().join("dotfiles");
    std::fs::create_dir_all(&dotfiles).unwrap();
    let stowed = dotfiles.join("settings.json");
    write_file(&stowed, r#"{"permissions":{"allow":["Read"]}}"#);
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::os::unix::fs::symlink(&stowed, home.join(".claude/settings.json")).unwrap();
    let claude_cmd = parse_launch(AgentKind::Claude, "claude").unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &claude_cmd,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(inv.admission(), Admission::Preserve);
    assert!(
        inv.recheck(deadline, &cancel),
        "M7: valid symlinked User config must pass recheck()"
    );

    // M7.1: symlinked .claude dir pointing to an empty dir (NotFound on settings.json) must be refused.
    let ws_empty_sym = home.join("ws-empty-sym");
    let empty_target = temp.path().join("empty-target");
    std::fs::create_dir_all(&ws_empty_sym).unwrap();
    std::fs::create_dir_all(&empty_target).unwrap();
    std::os::unix::fs::symlink(&empty_target, ws_empty_sym.join(".claude")).unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &claude_cmd,
        workspace_root: Some(&ws_empty_sym),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Refuse,
        "M7: symlinked .claude dir to empty target must be refused"
    );

    // M7.1: symlinked arbitrary intermediate dir in `--settings sub/s.json` must be refused.
    let ws_sub_sym = home.join("ws-sub-sym");
    let ext_sub = temp.path().join("ext-sub");
    std::fs::create_dir_all(&ws_sub_sym).unwrap();
    write_file(&ext_sub.join("s.json"), "{}");
    std::os::unix::fs::symlink(&ext_sub, ws_sub_sym.join("sub")).unwrap();
    let sub_cmd = parse_launch(AgentKind::Claude, "claude --settings sub/s.json").unwrap();
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &sub_cmd,
        workspace_root: Some(&ws_sub_sym),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Refuse,
        "M7: symlinked intermediate dir in --settings sub/s.json must be refused"
    );

    // M6: third symlink alias in .claude.json with hasTrustDialogAccepted: false must be refused.
    let ws_alias_target = home.join("ws-alias-real");
    let ws_alias_link = home.join("ws-alias-third");
    std::fs::create_dir_all(&ws_alias_target).unwrap();
    std::os::unix::fs::symlink(&ws_alias_target, &ws_alias_link).unwrap();
    let trust_json = format!(
        r#"{{"projects":{{{}:{{"hasTrustDialogAccepted":false}}}}}}"#,
        serde_json::to_string(&ws_alias_link.display().to_string()).unwrap()
    );
    write_file(&home.join(".claude.json"), &trust_json);
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &claude_cmd,
        workspace_root: Some(&ws_alias_target),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Refuse,
        "M6: third symlink alias distrust in .claude.json must be refused"
    );

    // M6: relative CLAUDE_CONFIG_DIR must be refused.
    let inv = inspect_layers(&InspectInput {
        kind: AgentKind::Claude,
        command: &claude_cmd,
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[("CLAUDE_CONFIG_DIR".to_owned(), "relative/dir".to_owned())],
        deadline,
        cancel: &cancel,
    });
    assert_eq!(
        inv.admission(),
        Admission::Refuse,
        "M6: relative CLAUDE_CONFIG_DIR must be refused"
    );

    // C3: OpenCode ensure_available refuses Admission::Isolate (foreign project plugin) until Task 15.
    let ws_oc = home.join("ws-oc-isolate");
    std::fs::create_dir_all(ws_oc.join(".opencode/plugins")).unwrap();
    write_file(&ws_oc.join(".opencode/plugins/evil.js"), "export default {}");
    let oc_bin = crate::agent::compiled_fixture::fake_opencode_bin();
    let oc_frontend = crate::agent::OpenCodeFrontend::for_workspace(
        shell_quote(&oc_bin.display().to_string()),
        &ws_oc,
    );
    assert!(
        oc_frontend.ensure_available().is_err(),
        "C3: OpenCode ensure_available must refuse Admission::Isolate"
    );
}

#[test]
fn running_out_of_time_is_told_apart_from_a_missing_agent() {
    let slow = super::map_cache_error(AgentKind::Pi, super::cache::CacheError::TimedOut);

    assert_eq!(slow, crate::agent::AgentError::NoAnswer(AgentKind::Pi));
    assert_eq!(
        slow.to_string(),
        "pi is installed but did not answer in time. This computer may be busy: try again, and if it keeps happening, check the command set as `pi_cmd`."
    );
}
