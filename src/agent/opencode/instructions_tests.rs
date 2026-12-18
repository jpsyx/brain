use super::*;
use crate::{
    access::AccessMode,
    actor::ActorContext,
    workspace::{WorkspaceContext, WorkspaceId, WorkspaceName},
};
use std::{os::unix::fs::PermissionsExt as _, sync::Arc};

fn prepared(root: &Path) -> LaunchRequest {
    let extension = root.join(".config/extensions/workspace.md");
    std::fs::create_dir_all(extension.parent().unwrap()).unwrap();
    std::fs::write(extension, "[workspace:context]\nShared workspace rules\n").unwrap();
    if !crate::workspace::WorkspaceManifest::path(root).exists() {
        crate::workspace::WorkspaceManifest::new(
            WorkspaceId::parse("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b").unwrap(),
        )
        .write_new(root)
        .unwrap();
    }
    let workspace = Arc::new(
        WorkspaceContext::new(
            root,
            WorkspaceId::parse("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b").unwrap(),
            WorkspaceName::parse("family").unwrap(),
            root,
            "pablo",
            root,
        )
        .unwrap(),
    );
    let actor: ActorContext = serde_json::from_value(serde_json::json!({
        "user_id":"pablo", "display_name":"Pablo", "channel":"email"
    }))
    .unwrap();
    LaunchRequest::from_trusted_context(
        workspace,
        actor,
        SessionPlan::resume(AgentSession::new("resumed").unwrap()),
        None,
        AccessMode::Unrestricted,
    )
    .prepare_instructions()
    .unwrap()
}

fn executable(path: &Path, body: &str) {
    let script = path.with_extension("py");
    let shebang = if Path::new("/usr/bin/python3").is_file() {
        "#!/usr/bin/python3"
    } else {
        "#!/usr/bin/env python3"
    };
    std::fs::write(&script, format!("{shebang}\n{body}\n")).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let parent = path.parent().expect("parent");
    let name = path.file_name().expect("file_name").to_str().expect("utf8");
    crate::agent::compiled_fixture::wrap_script(parent, name, &script, &[]);
}

#[test]
fn effective_native_and_inherited_prompts_are_preserved_exactly_once() {
    for inherited in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let script = temp.path().join("configured-opencode");
        let effective =
            serde_json::json!({"agent":{"brain":{"prompt":"User rules é🙂"}}}).to_string();
        let expected_cwd = temp.path().canonicalize().unwrap().display().to_string();
        executable(
            &script,
            &format!(
                "import os, sys\nif os.path.realpath(os.getcwd()) != {expected_cwd:?} or os.environ.get('BRAIN_ACTOR_ID') != 'pablo' or os.environ.get('TZ') != 'literal value':\n    sys.exit(64)\nif sys.argv[1:] != ['--model', 'configured-model', 'debug', 'config', '--pure']:\n    open('unsafe-marker', 'w').close()\n    sys.exit(64)\nprint({effective:?})",
            ),
        );
        let prefix = format!(
            "TZ='literal value' {} --model configured-model",
            shell_quote(&script.display().to_string())
        );
        let mut frontend = OpenCodeFrontend::for_workspace(&prefix, temp.path());
        if inherited {
            frontend.inherited_config = Some(effective);
        }
        let spec = frontend.launch_spec(&prepared(temp.path())).unwrap();
        assert!(spec.command.starts_with(&prefix));
        let config = &spec
            .environment
            .iter()
            .find(|(key, _)| key == "OPENCODE_CONFIG_CONTENT")
            .unwrap()
            .1;
        let value: serde_json::Value = serde_json::from_str(config).unwrap();
        let prompt = value["agent"]["brain"]["prompt"].as_str().unwrap();
        assert_eq!(prompt.matches("User rules é🙂").count(), 1, "{prompt}");
        assert!(prompt.contains("Shared workspace rules"));
        assert!(prompt.contains("Channel: email"));
        assert!(!temp.path().join("unsafe-marker").exists());
    }
}

#[test]
fn prefix_owned_config_is_refused_before_any_probe() {
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("configured-opencode");
    let marker = temp.path().join("probe-marker").display().to_string();
    executable(
        &script,
        &format!("open({marker:?}, 'w').close()\nprint('{{}}')"),
    );
    for prefix in [
        "OPENCODE_CONFIG_CONTENT='secret-config'",
        "env OPENCODE_CONFIG_CONTENT='secret-config'",
    ] {
        let frontend = OpenCodeFrontend::for_workspace(
            format!("{prefix} {}", shell_quote(&script.display().to_string())),
            temp.path(),
        );
        frontend
            .ensure_available()
            .expect_err("refuse before compatibility probe");
        assert!(!temp.path().join("probe-marker").exists());
        let error = frontend
            .launch_spec(&prepared(temp.path()))
            .expect_err("owned config assignment");
        assert!(
            error.to_string().contains("inherited environment"),
            "{error}"
        );
        assert!(!error.to_string().contains("secret-config"));
        assert!(!temp.path().join("probe-marker").exists());
    }
}

#[test]
fn malformed_unavailable_and_oversized_native_prompts_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("configured-opencode");
    let request = prepared(temp.path());
    for output in [
        "secret-invalid-json".to_owned(),
        "[]".to_owned(),
        r#"{"agent":[]}"#.to_owned(),
        r#"{"agent":{"brain":{"prompt":42}}}"#.to_owned(),
        serde_json::json!({"agent":{"brain":{"prompt":"x".repeat(20 * 1024)}}}).to_string(),
    ] {
        executable(&script, &format!("print({output:?})"));
        let frontend = OpenCodeFrontend::for_workspace(
            shell_quote(&script.display().to_string()),
            temp.path(),
        );
        let error = frontend
            .launch_spec(&request)
            .expect_err("invalid native prompt");
        assert!(!error.to_string().contains("secret-invalid-json"));
    }
    executable(&script, "import sys\nsys.exit(64)");
    let frontend =
        OpenCodeFrontend::for_workspace(shell_quote(&script.display().to_string()), temp.path());
    assert!(frontend.launch_spec(&request).is_err());
}

#[test]
fn instructions_probe_isolates_xdg_state_and_cache_home_to_avoid_stale_locks() {
    let temp = tempfile::tempdir().unwrap();
    let caller_state = temp.path().join("caller-state");
    let caller_cache = temp.path().join("caller-cache");
    std::fs::create_dir_all(&caller_state).unwrap();
    std::fs::create_dir_all(&caller_cache).unwrap();
    let script = temp.path().join("opencode");
    executable(
        &script,
        &format!(
            "import json, os, pathlib, sys\n\
             state = os.environ.get('XDG_STATE_HOME', '')\n\
             cache = os.environ.get('XDG_CACHE_HOME', '')\n\
             if not state or state == {caller_state:?} or not cache or cache == {caller_cache:?}:\n    \
                 sys.exit(65)\n\
             (pathlib.Path(state) / 'opencode' / 'locks').mkdir(parents=True, exist_ok=True)\n\
             print(json.dumps({{'agent': {{'brain': {{'prompt': 'isolated-ok'}}}}}}))",
            caller_state = caller_state.display().to_string(),
            caller_cache = caller_cache.display().to_string(),
        ),
    );
    let env = vec![
        (
            "PATH".to_owned(),
            std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_owned()),
        ),
        ("HOME".to_owned(), temp.path().display().to_string()),
        (
            "XDG_STATE_HOME".to_owned(),
            caller_state.display().to_string(),
        ),
        (
            "XDG_CACHE_HOME".to_owned(),
            caller_cache.display().to_string(),
        ),
    ];
    let resolved = super::instructions::resolve_with(
        &shell_quote(&script.display().to_string()),
        temp.path(),
        &env,
        crate::agent::command_probe::Budget::default_now(),
        &crate::agent::command_probe::CancelToken::new(),
    )
    .expect("instructions probe should isolate XDG_STATE_HOME and XDG_CACHE_HOME");
    assert_eq!(resolved.as_deref(), Some("isolated-ok"));
    assert!(
        !caller_state.join("opencode").exists(),
        "read-only instructions probe must never leave locks in caller XDG_STATE_HOME"
    );
}
