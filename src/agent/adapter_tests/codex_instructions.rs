use super::*;
use std::os::unix::fs::PermissionsExt as _;

#[test]
fn codex_preserves_effective_developer_instructions_and_configured_prefix() {
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("codex-fixture.py");
    let output = serde_json::json!([{
        "type":"message", "role":"developer",
        "content":[{"type":"input_text","text":"Existing profile rules '\"é🙂"}],
        "internal_chat_message_metadata_passthrough":{
            "content_item_kinds":["generic.developer_instructions"],
            "content_item_metadata":[{"provenance":{"type":"developer_instructions","from_additional_requirements":false}}]
        }
    }]);
    let shebang = if std::path::Path::new("/usr/bin/python3").is_file() {
        "#!/usr/bin/python3"
    } else {
        "#!/usr/bin/env python3"
    };
    let output_str = output.to_string();
    std::fs::write(
        &script,
        format!(
            "{shebang}\nimport sys\nargs = sys.argv[1:]\nif ' mcp list --json ' in ' ' + ' '.join(args) + ' ':\n    print('[]')\n    sys.exit(0)\nif args[:4] != ['--profile', 'chosen', 'debug', 'prompt-input']:\n    sys.exit(64)\nprint({output_str:?})\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let bin = crate::agent::compiled_fixture::wrap_script(temp.path(), "codex-fixture", &script, &[]);
    let request = prepared(temp.path());
    let prefix = format!(
        "{} --profile chosen",
        shell_quote(&bin.display().to_string())
    );
    let spec = CodexFrontend::new(&prefix).launch_spec(&request).unwrap();
    assert!(spec.command.starts_with(&prefix));
    assert!(
        spec.command.contains("Existing profile rules"),
        "{}",
        spec.command
    );
    assert!(spec.command.contains("Workspace guidance"));
    assert!(spec.command.contains(" resume 'resume-session'"));
}

fn prepared(root: &std::path::Path) -> LaunchRequest {
    let extension = root.join(".config/extensions/workspace.md");
    std::fs::create_dir_all(extension.parent().unwrap()).unwrap();
    std::fs::write(extension, "[workspace:context]\nWorkspace guidance\n").unwrap();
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
    LaunchRequest::from_trusted_context(
        workspace,
        actor(),
        SessionPlan::resume(AgentSession::new("resume-session").unwrap()),
        None,
        AccessMode::Unrestricted,
    )
    .prepare_instructions()
    .unwrap()
}

#[test]
fn codex_suppresses_quoted_dotted_mcps_and_integrations_only_for_the_probe() {
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("codex-suppression-fixture.py");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex/fake_codex.sh");
    let shebang = if std::path::Path::new("/usr/bin/python3").is_file() {
        "#!/usr/bin/python3"
    } else {
        "#!/usr/bin/env python3"
    };
    let fixture_str = fixture.display().to_string();
    let expected = r#"mcp_servers={"foo.bar\"é"={enabled=false}}"#;
    std::fs::write(
        &script,
        format!(
            "{shebang}\nimport os, sys\nargs = sys.argv[1:]\njoined = ' ' + ' '.join(args) + ' '\nif ' mcp list --json ' in joined:\n    print('[{{\"name\":\"foo.bar\\\\\"é\",\"enabled\":true}}]')\n    sys.exit(0)\nif {expected:?} not in args:\n    open('unsafe-marker', 'w').close()\n    sys.exit(64)\nif ' --disable apps --disable plugins --disable hooks --disable shell_snapshot ' not in joined:\n    open('unsafe-marker', 'w').close()\n    sys.exit(64)\nif os.environ.get('BRAIN_ACTOR_ID') != 'pablo':\n    sys.exit(64)\nos.execv({fixture_str:?}, [{fixture_str:?}] + args)\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let bin = crate::agent::compiled_fixture::wrap_script(
        temp.path(),
        "codex-suppression-fixture",
        &script,
        &[],
    );
    let spec = CodexFrontend::new(shell_quote(&bin.display().to_string()))
        .launch_spec(&prepared(temp.path()))
        .unwrap();
    assert!(!temp.path().join("unsafe-marker").exists());
    assert!(!spec.command.contains("--disable apps"));
    assert!(!spec.command.contains("mcp_servers="));
    assert!(spec.command.contains("Workspace guidance"));
}

#[test]
fn codex_rejects_malformed_inventory_and_opaque_shell_commands() {
    let temp = tempfile::tempdir().unwrap();
    let request = prepared(temp.path());
    for command in [
        "printf secret-invalid-inventory",
        "sh -c 'printf fake'",
        "codex && printf fake",
    ] {
        let error = CodexFrontend::new(command)
            .launch_spec(&request)
            .expect_err("unsafe introspection");
        assert!(
            error
                .to_string()
                .contains("Existing instructions were not replaced")
        );
        assert!(!error.to_string().contains("secret-invalid-inventory"));
    }
}
