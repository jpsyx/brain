use super::*;
use crate::agent::AgentKind;

#[test]
fn oversized_unicode_append_file_reports_size_before_utf8_decoding() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("large.md"), "🙂".repeat(6000)).unwrap();
    let command = format!(
        "{} --append-system-prompt-file large.md",
        crate::agent::compiled_fixture::fake_claude_bin().display()
    );
    let frontend = ClaudeFrontend::new(command, temp.path().into(), temp.path().join("projects"));
    let error = frontend
        .launch_spec(&prepared(temp.path()))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("20 KiB") && error.contains("shorten"),
        "{error}"
    );
}

fn prepared(root: &std::path::Path) -> LaunchRequest {
    let extension = root.join(".config/extensions/workspace.md");
    std::fs::create_dir_all(extension.parent().unwrap()).unwrap();
    std::fs::write(extension, "[workspace:context]\nWorkspace rule\n").unwrap();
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
        SessionPlan::resume(AgentSession::new("resumed").unwrap()),
        None,
        AccessMode::Unrestricted,
    )
    .prepare_instructions()
    .unwrap()
}

#[test]
fn claude_retains_configured_inline_and_file_append_instructions_on_resume() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("custom rules.md"),
        "Existing file rules é🙂",
    )
    .unwrap();
    for option in [
        "--append-system-prompt 'Existing inline rules'",
        "--append-system-prompt-file 'custom rules.md'",
    ] {
        let prefix = format!(
            "{} --system-prompt-snapshot on {option}",
            crate::agent::compiled_fixture::fake_claude_bin().display()
        );
        let frontend =
            ClaudeFrontend::new(&prefix, temp.path().into(), temp.path().join("projects"));
        let spec = frontend.launch_spec(&prepared(temp.path())).unwrap();
        let args = instructions::arguments(&spec);
        let last = args
            .windows(2)
            .rfind(|pair| pair[0] == "--append-system-prompt")
            .unwrap();
        assert!(last[1].contains("Existing"), "{}", last[1]);
        assert!(last[1].contains("Workspace rule"));
        assert!(
            args.windows(2)
                .rfind(|pair| pair[0] == "--system-prompt-snapshot")
                .is_some_and(|pair| pair[1] == "off")
        );
        assert_eq!(spec.cwd, temp.path());
        assert!(instructions::delivered(AgentKind::Claude, &spec, &args).contains("Existing"));
    }
}

#[test]
fn claude_refuses_unproven_snapshot_support_before_launch_preparation() {
    let temp = tempfile::tempdir().unwrap();
    let frontend = ClaudeFrontend::new(
        "printf old-help",
        temp.path().into(),
        temp.path().join("projects"),
    );
    assert!(frontend.launch_spec(&prepared(temp.path())).is_err());
}

#[test]
fn claude_refuses_prefixes_that_cannot_receive_trusted_options() {
    let temp = tempfile::tempdir().unwrap();
    let command = format!(
        "{} -- user-text",
        crate::agent::compiled_fixture::fake_claude_bin().display()
    );
    let frontend = ClaudeFrontend::new(command, temp.path().into(), temp.path().join("projects"));
    assert!(frontend.launch_spec(&prepared(temp.path())).is_err());
}

#[test]
fn claude_composes_double_quoted_append_instructions_without_changing_literals() {
    let temp = tempfile::tempdir().unwrap();
    let command = format!(
        r#"{} --append-system-prompt "ordinary\q literal\n slash\\ quote\" dollar\$ tick\` é\🙂""#,
        crate::agent::compiled_fixture::fake_claude_bin().display()
    );
    let frontend = ClaudeFrontend::new(command, temp.path().into(), temp.path().join("projects"));
    let spec = frontend.launch_spec(&prepared(temp.path())).unwrap();
    let args = instructions::arguments(&spec);
    let delivered = instructions::delivered(AgentKind::Claude, &spec, &args);
    assert!(delivered.starts_with(r#"ordinary\q literal\n slash\ quote" dollar$ tick` é\🙂"#));
    assert!(delivered.contains("Workspace rule"));
}

#[test]
fn claude_rejects_a_relative_executable_in_the_launch_workspace() {
    let temp = tempfile::tempdir().unwrap();
    let _bin = crate::agent::compiled_fixture::wrap_script(
        temp.path(),
        "configured-claude",
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude/fake_claude.sh"),
        &[],
    );
    let frontend = ClaudeFrontend::new(
        "./configured-claude",
        temp.path().into(),
        temp.path().join("projects"),
    );
    assert!(frontend.launch_spec(&prepared(temp.path())).is_err());
}

#[test]
fn claude_help_probe_uses_isolated_environment_with_prefix_assignments() {
    let temp = tempfile::tempdir().unwrap();
    let help_file = temp.path().join("help.txt");
    std::fs::write(
        &help_file,
        "--append-system-prompt --append-system-prompt-file --system-prompt-snapshot <on|off>\n",
    )
    .unwrap();
    // Prefix assignment NO_COLOR=1 is forwarded to the isolated --help probe,
    // while launch identity variables (BRAIN_ACTOR_ID) must NOT leak.
    let cfg = format!(
        "REQUIRE_ENV:NO_COLOR=1\nHELP_FILE={}\nDEFAULT_EXIT=0\n",
        help_file.display()
    );
    let bin = crate::agent::compiled_fixture::install_fixture(
        temp.path(),
        "configured-claude",
        &cfg,
    );
    let frontend = ClaudeFrontend::new(
        format!("NO_COLOR=1 {}", shell_quote(&bin.display().to_string())),
        temp.path().into(),
        temp.path().join("projects"),
    );
    frontend.launch_spec(&prepared(temp.path())).unwrap();

    let leak_cfg = format!(
        "REQUIRE_ENV:BRAIN_ACTOR_ID=pablo\nHELP_FILE={}\nDEFAULT_EXIT=0\n",
        help_file.display()
    );
    let leak_bin = crate::agent::compiled_fixture::install_fixture(
        temp.path(),
        "leak-check-claude",
        &leak_cfg,
    );
    let leak_frontend = ClaudeFrontend::new(
        shell_quote(&leak_bin.display().to_string()),
        temp.path().into(),
        temp.path().join("projects"),
    );
    assert!(
        leak_frontend.launch_spec(&prepared(temp.path())).is_err(),
        "claude --help probe must not inherit BRAIN_ACTOR_ID"
    );
}

fn assert_composed_append_option(root: &std::path::Path, option: &str, prior: &str) {
    let base = format!(
        "TZ='literal value' {} --model 'configured-model'",
        crate::agent::compiled_fixture::fake_claude_bin().display()
    );
    let suffix = "--permission-mode 'default'";
    let frontend = ClaudeFrontend::new(
        format!("{base} {option} {suffix}"),
        root.into(),
        root.join("projects"),
    );
    let spec = frontend.launch_spec(&prepared(root)).unwrap();
    let args = instructions::arguments(&spec);
    let payload = instructions::delivered(AgentKind::Claude, &spec, &args);
    assert!(
        payload.starts_with(&format!("{prior}\n\n")),
        "{option}: {payload}"
    );
    assert!(payload.contains("Workspace rule"));
    assert_eq!(
        args.iter()
            .filter(|argument| argument.as_str() == "--append-system-prompt")
            .count(),
        1
    );
    assert!(
        !args
            .iter()
            .any(|argument| argument.starts_with("--append-system-prompt-file"))
    );
    assert!(
        spec.command
            .starts_with(&format!("{base}  {suffix} --system-prompt-snapshot off")),
        "unrelated prefix bytes changed: {}",
        spec.command
    );
}

#[test]
fn claude_preserves_split_quoted_and_escaped_inline_append_options() {
    let temp = tempfile::tempdir().unwrap();
    let prior = "Existing inline rules = '\" é🙂 \\q";
    for flag in [
        "--append-system-'prompt'",
        r"--append-system-\prompt",
        "--append-system-\"prompt\"",
    ] {
        for separator in [" ", "="] {
            assert_composed_append_option(
                temp.path(),
                &format!("{flag}{separator}{}", shell_quote(prior)),
                prior,
            );
        }
    }
}

#[test]
fn claude_preserves_split_quoted_and_escaped_file_append_options() {
    let temp = tempfile::tempdir().unwrap();
    let filename = "custom rules é.md";
    let prior = "Existing file rules = '\" é🙂 \\q";
    std::fs::write(temp.path().join(filename), prior).unwrap();
    for flag in [
        "--append-system-'prompt-file'",
        r"--append-system-\prompt-file",
        "--append-system-\"prompt-file\"",
    ] {
        for separator in [" ", "="] {
            assert_composed_append_option(
                temp.path(),
                &format!("{flag}{separator}{}", shell_quote(filename)),
                prior,
            );
        }
    }
}

#[test]
fn claude_validates_files_named_by_split_quoted_and_escaped_append_options() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("invalid rules.md"), [0xff]).unwrap();
    for filename in ["missing rules.md", "invalid rules.md"] {
        for flag in [
            "--append-system-'prompt-file'",
            r"--append-system-\prompt-file",
        ] {
            for separator in [" ", "="] {
                let command = format!(
                    "{} {flag}{separator}{}",
                    crate::agent::compiled_fixture::fake_claude_bin().display(),
                    shell_quote(filename)
                );
                let frontend =
                    ClaudeFrontend::new(command, temp.path().into(), temp.path().join("projects"));
                let error = frontend
                    .launch_spec(&prepared(temp.path()))
                    .expect_err("configured file must be read and validated");
                assert!(
                    error
                        .to_string()
                        .contains("cannot preserve Claude launch instructions")
                );
            }
        }
    }
}
