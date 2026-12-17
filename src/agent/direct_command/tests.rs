use super::is_direct_invocation;

const CLAUDE_FLAGS: [&str; 7] = [
    "--",
    "--mcp-config",
    "--strict-mcp-config",
    "--append-system-prompt",
    "--session-id",
    "--resume",
    "--bare",
];

const PI_FLAGS: [&str; 6] = [
    "--",
    "--session-id",
    "--append-system-prompt",
    "--skill",
    "--no-skills",
    "--extension",
];

#[test]
fn a_plain_invocation_of_the_named_executable_is_direct() {
    assert!(is_direct_invocation("claude", "claude", &CLAUDE_FLAGS));
    assert!(is_direct_invocation(
        "/opt/homebrew/bin/claude --dangerously-skip-permissions",
        "claude",
        &CLAUDE_FLAGS
    ));
    assert!(is_direct_invocation("pi", "pi", &PI_FLAGS));
    assert!(is_direct_invocation(
        "pi --model 'anthropic/claude-opus-5'",
        "pi",
        &PI_FLAGS
    ));
}

#[test]
fn each_frontend_owns_its_own_flag_set() {
    // `--skill` is Brain's to supply for pi, but means nothing for Claude.
    assert!(!is_direct_invocation("pi --skill /skills", "pi", &PI_FLAGS));
    assert!(!is_direct_invocation("pi -ns", "pi", &PI_FLAGS));
    assert!(!is_direct_invocation("pi -e /custom.ts", "pi", &PI_FLAGS));
    assert!(is_direct_invocation(
        "pi --model --no-skills",
        "pi",
        &PI_FLAGS
    ));
    assert!(!is_direct_invocation("claude -r abc", "claude", &CLAUDE_FLAGS));
    assert!(is_direct_invocation(
        "claude --model --bare",
        "claude",
        &CLAUDE_FLAGS
    ));
    assert!(is_direct_invocation(
        "claude --model sonnet",
        "claude",
        &CLAUDE_FLAGS
    ));
}

#[test]
fn a_command_that_already_passes_an_owned_flag_is_not_direct() {
    for command in [
        "pi --session-id abc",
        "pi --session-id=abc",
        "pi --no-skills",
        "pi -- hello",
    ] {
        assert!(
            !is_direct_invocation(command, "pi", &PI_FLAGS),
            "{command} passes a flag Brain owns"
        );
    }
}

#[test]
fn a_different_executable_is_never_direct() {
    assert!(!is_direct_invocation("pi-wrapper", "pi", &PI_FLAGS));
    assert!(!is_direct_invocation("npx pi", "pi", &PI_FLAGS));
}

#[test]
fn anything_a_shell_would_expand_or_chain_is_not_direct() {
    for command in [
        "sh -c 'exec pi'",
        "pi && echo done",
        "pi $EXTRA",
        "pi `hostname`",
        "pi > /tmp/out",
        "pi 'unterminated",
    ] {
        assert!(
            !is_direct_invocation(command, "pi", &PI_FLAGS),
            "{command} is not a plain word list"
        );
    }
}

#[test]
fn an_empty_command_is_not_direct() {
    assert!(!is_direct_invocation("   ", "pi", &PI_FLAGS));
}

#[test]
fn double_quoted_backslashes_follow_shell_literal_rules() {
    let command = r#"claude "ordinary\q literal\n slash\\ quote\" dollar\$ tick\` Unicodeé\🙂" outside\q 'single\q'"#;
    assert_eq!(
        super::parse(command).unwrap(),
        [
            "claude",
            r#"ordinary\q literal\n slash\ quote" dollar$ tick` Unicodeé\🙂"#,
            "outsideq",
            r"single\q",
        ]
    );
    for command in [
        r#"claude "expand$HOME""#,
        r#"claude "substitute`hostname`""#,
        r#"claude "literal\q" && echo unsafe"#,
        "claude \\\ncontinued",
    ] {
        assert!(super::parse(command).is_none(), "{command}");
    }
}

#[test]
fn unquoted_tilde_expansion_is_not_a_literal_instruction() {
    assert!(super::parse("claude --append-system-prompt ~").is_none());
    assert_eq!(
        super::parse("claude --append-system-prompt '~'").unwrap(),
        ["claude", "--append-system-prompt", "~"]
    );
}

#[test]
fn dynamic_shell_classes_are_refused_and_quoted_literals_remain_literal() {
    for dynamic in [
        "$HOME",
        "${HOME}",
        "$(hostname)",
        "`hostname`",
        "$((1+1))",
        "*.md",
        "file?.md",
        "[ab].md",
        "{a,b}.md",
        "~",
        "~/rules",
        "~other/rules",
        "foo\\\nbar",
        "\"foo\\\nbar\"",
    ] {
        assert!(
            super::parse(&format!("claude {dynamic}")).is_none(),
            "{dynamic}"
        );
    }
    assert_eq!(
        super::parse(
            r#"claude '$HOME ${HOME} $(hostname) `hostname` *.md {a,b} ~' "*.md {a,b} ~""#
        )
        .unwrap(),
        [
            "claude",
            "$HOME ${HOME} $(hostname) `hostname` *.md {a,b} ~",
            "*.md {a,b} ~"
        ]
    );
}

#[test]
fn parse_launch_accepts_option_looking_literal_values_and_rejects_unsafe_forms() {
    use crate::agent::AgentKind;

    let parsed = super::parse_launch(AgentKind::Pi, "pi --model '--approve' -na")
        .expect("flag-like value stays literal data");
    assert_eq!(parsed.executable, std::path::PathBuf::from("pi"));
    assert_eq!(parsed.args, ["--model=--approve", "--no-approve"]);

    for raw in [
        "pi --",
        "pi -a",
        "pi --model",
        "pi x",
        "sh -c 'pi'",
        "BRAIN_LIFECYCLE_DIR=x pi",
        "BRAIN_OPENCODE_RESUME_ID=x pi",
        "env BRAIN_LIFECYCLE_DIR=x pi",
        "pi $(touch sentinel)",
        "\npi",
        "pi\r",
        "\x0bpi",
    ] {
        assert!(
            super::parse_launch(AgentKind::Pi, raw).is_err(),
            "expected rejection for {raw:?}"
        );
    }
}

#[test]
fn parse_launch_never_executes_an_invalid_canary_command() {
    use crate::agent::AgentKind;
    use std::os::unix::fs::PermissionsExt as _;

    let temporary = tempfile::tempdir().expect("tempdir");
    let canary = temporary.path().join("canary");
    let executable = temporary.path().join("fake-pi");
    std::fs::write(
        &executable,
        format!(
            "#!/usr/bin/env python3\nopen({:?}, 'w').write('ran')\n",
            canary.display().to_string()
        ),
    )
    .expect("write canary executable");
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700))
        .expect("chmod canary");
    let quoted = crate::agent::frontend::shell_quote(&executable.display().to_string());
    for suffix in ["--", "-a", "--model", "positional", "--unknown=1"] {
        assert!(super::parse_launch(AgentKind::Pi, &format!("{quoted} {suffix}")).is_err());
        assert!(!canary.exists(), "canary ran for {suffix}");
    }
    assert!(
        super::parse_launch(AgentKind::Pi, &format!("BRAIN_LIFECYCLE_DIR=x {quoted}")).is_err()
    );
    assert!(!canary.exists());
}

#[test]
fn parse_launch_screens_prefixes_wrappers_and_control_bytes_without_leaking_values() {
    use crate::agent::AgentKind;

    let allowed = super::parse_launch(
        AgentKind::Pi,
        "NO_COLOR=1 env NO_COLOR=1 PI_OFFLINE=1 TZ='UTC 0' '/opt/my tools/pi' --model \"don't\"",
    )
    .expect("allowed non-authority prefixes");
    assert_eq!(
        allowed.assignments,
        [
            ("NO_COLOR".to_owned(), "1".to_owned()),
            ("PI_OFFLINE".to_owned(), "1".to_owned()),
            ("TZ".to_owned(), "UTC 0".to_owned()),
        ]
    );
    assert!(!allowed.is_wrapper());
    let rendered = allowed.render_shell();
    assert_eq!(
        super::parse_launch(AgentKind::Pi, &rendered).expect("round-trip"),
        allowed
    );
    let debug = format!("{allowed:?}");
    assert!(!debug.contains("my tools"), "{debug}");
    assert!(!debug.contains("don't"), "{debug}");

    let custom_name =
        super::parse_launch(AgentKind::Claude, "/opt/bin/claude-custom --model sonnet")
            .expect("custom executable name stays advisory");
    assert!(custom_name.is_wrapper());

    for (kind, raw) in [
        (AgentKind::Pi, ""),
        (AgentKind::Pi, "   \t  "),
        (AgentKind::Pi, "NO_COLOR=1"),
        (AgentKind::Pi, "NO_COLOR=1 NO_COLOR=0 pi"),
        (AgentKind::Pi, "NO_COLOR=1 env NO_COLOR=0 pi"),
        (AgentKind::Pi, "env -i pi"),
        (AgentKind::Pi, "env -u HOME pi"),
        (AgentKind::Pi, "env -S 'NO_COLOR=1 pi'"),
        (AgentKind::Pi, "env -- pi"),
        (AgentKind::Pi, "env 'BRAIN_ROOT=/tmp/secret' pi"),
        (AgentKind::Pi, "env env BRAIN_ROOT=/tmp/secret pi"),
        (AgentKind::Pi, "'BRAIN_ROOT=/tmp/secret' pi"),
        (AgentKind::Pi, "1=bad pi"),
        (AgentKind::Pi, "LD_PRELOAD=/tmp/secret.so pi"),
        (
            AgentKind::Claude,
            "DYLD_INSERT_LIBRARIES=/tmp/secret.dylib claude",
        ),
        (AgentKind::Pi, "NODE_OPTIONS=--require=/tmp/secret pi"),
        (AgentKind::Claude, "PYTHONPATH=/tmp/secret claude"),
        (AgentKind::Pi, "PATH=/tmp/secret pi"),
        (AgentKind::Pi, "HOME=/tmp/secret pi"),
        (AgentKind::OpenCode, "XDG_CONFIG_HOME=/tmp/secret opencode"),
        (
            AgentKind::OpenCode,
            "OPENCODE_CONFIG_CONTENT='{\"a\":1}' opencode",
        ),
        (
            AgentKind::OpenCode,
            "env OPENCODE_CONFIG_CONTENT='{\"a\":1}' opencode",
        ),
        (AgentKind::Claude, "CLAUDE_CONFIG_DIR=/tmp/secret claude"),
        (AgentKind::Codex, "CODEX_HOME=/tmp/secret codex"),
        (AgentKind::Pi, "PI_CODING_AGENT_DIR=/tmp/secret pi"),
        (AgentKind::Pi, "UNKNOWN_VAR=secret pi"),
        (AgentKind::Claude, "PI_OFFLINE=1 claude"),
        (AgentKind::Codex, "OPENCODE_DISABLE_AUTOUPDATE=1 codex"),
        (AgentKind::Pi, "SH -c pi"),
        (AgentKind::Pi, "/bin/zsh -c pi"),
        (AgentKind::Pi, "npx pi"),
        (AgentKind::Pi, "node cli.js"),
        (AgentKind::Pi, "python3.11 -c 'print(1)'"),
        (AgentKind::Pi, "sudo pi"),
        (AgentKind::Pi, "eval pi"),
        (AgentKind::Pi, "exec pi"),
        (AgentKind::Pi, "env"),
        (AgentKind::Pi, "pi\0"),
        (AgentKind::Pi, "\x0cpi"),
        (AgentKind::Pi, "pi --model 'secret\nline'"),
    ] {
        let error = super::parse_launch(kind, raw)
            .expect_err(&format!("expected rejection for {kind:?} {raw:?}"));
        let message = error.to_string();
        assert!(!message.contains("secret"), "{raw:?} -> {message}");
        assert!(!message.contains("UNKNOWN_VAR"), "{raw:?} -> {message}");
    }
}

#[test]
fn resolve_executable_expands_only_single_exec_pinned_shell_forwarders() {
    use super::prefix::{
        ResolveError, is_allowed_prefix_assignment, is_loader_or_interpreter_var,
        resolve_executable,
    };
    use crate::agent::AgentKind;
    use std::os::unix::fs::PermissionsExt as _;

    // Sanity check: no loader variable is ever in the allowlist.
    for kind in AgentKind::ALL {
        assert!(!is_allowed_prefix_assignment(kind, "LD_PRELOAD"));
        assert!(!is_allowed_prefix_assignment(kind, "DYLD_INSERT_LIBRARIES"));
        assert!(!is_allowed_prefix_assignment(kind, "BRAIN_ROOT"));
        assert!(is_loader_or_interpreter_var("LD_AUDIT"));
    }

    let temporary = tempfile::tempdir().expect("tempdir");
    let canonical_dir = std::fs::canonicalize(temporary.path()).expect("canonical tempdir");
    let target = crate::agent::compiled_fixture::install_fixture(&canonical_dir, "claude", "");

    let quoted_target = crate::agent::frontend::shell_quote(&target.display().to_string());
    let forwarder = canonical_dir.join("claude-forwarder");
    std::fs::write(
        &forwarder,
        format!("#!/bin/sh\n# comment\n\nNO_COLOR=1 exec {quoted_target} --model sonnet \"$@\"\n"),
    )
    .expect("write forwarder");
    std::fs::set_permissions(&forwarder, std::fs::Permissions::from_mode(0o700))
        .expect("chmod forwarder");

    let parsed = super::parse_launch(
        AgentKind::Claude,
        &format!(
            "{} --verbose",
            crate::agent::frontend::shell_quote(&forwarder.display().to_string())
        ),
    )
    .expect("parse forwarder");
    let resolved = resolve_executable(AgentKind::Claude, &parsed, None, None)
        .expect("resolve valid shell forwarder");
    assert_eq!(resolved.resolved_executable, target);
    assert_eq!(resolved.forwarder_chain, vec![forwarder.clone()]);
    assert!(resolved.command.is_wrapper());
    assert_eq!(
        resolved.command.assignments,
        vec![("NO_COLOR".to_owned(), "1".to_owned())]
    );
    assert_eq!(resolved.command.args, ["--model", "sonnet", "--verbose"]);

    // Conflicting option between forwarder and caller is rejected.
    let conflicting = super::parse_launch(
        AgentKind::Claude,
        &format!(
            "{} --model opus",
            crate::agent::frontend::shell_quote(&forwarder.display().to_string())
        ),
    )
    .expect("parse conflicting");
    assert!(matches!(
        resolve_executable(AgentKind::Claude, &conflicting, None, None),
        Err(ResolveError::Rejected(_))
    ));

    // C1: symlink to forbidden shell/interpreter is rejected after canonicalization.
    let sym_shell = canonical_dir.join("my-claude");
    std::os::unix::fs::symlink("/bin/sh", &sym_shell).expect("symlink to sh");
    let sym_parsed = super::parse_launch(
        AgentKind::Claude,
        &crate::agent::frontend::shell_quote(&sym_shell.display().to_string()),
    )
    .expect("parse symlink");
    assert!(matches!(
        resolve_executable(AgentKind::Claude, &sym_parsed, None, None),
        Err(ResolveError::Rejected(_))
    ));

    // C1: env-prefixed shell shebang smuggling and arbitrary python3 interpreter scripts are rejected.
    for (name, content) in [
        ("env-assign-sh", "#!/usr/bin/env FOO=bar sh\nexec /bin/true\n"),
        ("env-s-sh", "#!/usr/bin/env -S 'sh'\nexec /bin/true\n"),
        ("py-script", "#!/usr/bin/env python3\nimport sys\nsys.exit(0)\n"),
        (
            "bad-posix-exec",
            &format!("#!/bin/sh\nexec NO_COLOR=1 {quoted_target} \"$@\"\n"),
        ),
    ] {
        let bad = canonical_dir.join(name);
        std::fs::write(&bad, content).expect("write bad script");
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        let bad_parsed = super::parse_launch(
            AgentKind::Claude,
            &crate::agent::frontend::shell_quote(&bad.display().to_string()),
        )
        .expect("parse bad");
        assert!(
            matches!(
                resolve_executable(AgentKind::Claude, &bad_parsed, None, None),
                Err(ResolveError::Rejected(_))
            ),
            "expected rejection for {name}"
        );
    }

    // M2: relative executable with separator is rejected instead of resolving in workspace.
    let rel_parsed =
        super::parse_launch(AgentKind::Claude, "./claude").expect("parse relative");
    assert!(matches!(
        resolve_executable(AgentKind::Claude, &rel_parsed, Some(&canonical_dir), None),
        Err(ResolveError::Rejected(_))
    ));

    // M4: high-authority flags are excluded from isolated_probe_args.
    let bypass = super::parse_launch(
        AgentKind::Claude,
        "claude --model sonnet --dangerously-skip-permissions --chrome --ide",
    )
    .expect("parse claude bypass");
    assert_eq!(
        bypass
            .isolated_probe_args(AgentKind::Claude)
            .expect("isolated probe args"),
        ["--model", "sonnet"]
    );

    // N3: intra-command conflicts are rejected.
    assert!(
        super::parse_launch(
            AgentKind::Claude,
            "claude --permission-mode default --dangerously-skip-permissions"
        )
        .is_err()
    );
    assert!(
        super::parse_launch(
            AgentKind::Codex,
            "codex --sandbox read-only --dangerously-bypass-approvals-and-sandbox"
        )
        .is_err()
    );
    assert!(super::parse_launch(AgentKind::Pi, "pi --tools read --no-tools").is_err());

    // Opaque, conditional, dropping, reordering, unpinned, or dangling shell wrappers are rejected.
    let bad_scripts = [
        format!("#!/bin/sh\nif [ \"$1\" = x ]; then :; fi\nexec {quoted_target} \"$@\"\n"),
        format!("#!/bin/sh\nshift\nexec {quoted_target} \"$@\"\n"),
        format!("#!/bin/sh\nexec {quoted_target} \"$@\" --verbose\n"),
        format!("#!/bin/sh\nexec {quoted_target} $@\n"),
        format!("#!/bin/sh\nexec {quoted_target} \"$1\"\n"),
        format!("#!/bin/sh\nexec {quoted_target}\n"),
        "#!/bin/sh\nexec claude \"$@\"\n".to_owned(),
        format!("#!/bin/sh\nexec {quoted_target} --model \"$@\"\n"),
        format!("#!/bin/sh\nexec {quoted_target} --bare \"$@\"\n"),
        format!("#!/bin/sh\nexec BRAIN_ROOT=/x {quoted_target} \"$@\"\n"),
        "#!/bin/sh\nexec /bin/sh -c claude \"$@\"\n".to_owned(),
        format!("#!/bin/sh -x\nexec {quoted_target} \"$@\"\n"),
        format!("#!/bin/sh\nexec -a spoof {quoted_target} \"$@\"\n"),
        "#!/bin/sh\n# empty\n".to_owned(),
    ];
    for (index, script) in bad_scripts.iter().enumerate() {
        let path = canonical_dir.join(format!("bad-{index}"));
        std::fs::write(&path, script).expect("write bad script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        let parsed = super::parse_launch(
            AgentKind::Claude,
            &crate::agent::frontend::shell_quote(&path.display().to_string()),
        )
        .expect("parse bad script");
        assert!(
            matches!(
                resolve_executable(AgentKind::Claude, &parsed, None, None),
                Err(ResolveError::Rejected(_))
            ),
            "expected rejection for script {index}: {script:?}"
        );
    }

    // Self-cycle is rejected.
    let cycle = canonical_dir.join("cycle");
    std::fs::write(
        &cycle,
        format!(
            "#!/bin/sh\nexec {} \"$@\"\n",
            crate::agent::frontend::shell_quote(&cycle.display().to_string())
        ),
    )
    .expect("write cycle");
    std::fs::set_permissions(&cycle, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    let cycle_parsed = super::parse_launch(
        AgentKind::Claude,
        &crate::agent::frontend::shell_quote(&cycle.display().to_string()),
    )
    .expect("parse cycle");
    assert!(matches!(
        resolve_executable(AgentKind::Claude, &cycle_parsed, None, None),
        Err(ResolveError::Rejected(_))
    ));

    // Missing executable maps to NotFound.
    let missing =
        super::parse_launch(AgentKind::Claude, "brain-no-such-binary-xyz").expect("parse missing");
    assert!(matches!(
        resolve_executable(
            AgentKind::Claude,
            &missing,
            None,
            Some(canonical_dir.as_os_str())
        ),
        Err(ResolveError::NotFound)
    ));
}
