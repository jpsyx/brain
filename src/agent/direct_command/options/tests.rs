use std::collections::BTreeSet;

use super::*;
use crate::agent::registrations;

#[test]
fn every_registered_grammar_has_unique_aliases_and_valid_conflicts() {
    for registration in registrations() {
        let grammar = registration.command_grammar();
        assert_eq!(grammar.executable, registration.kind().as_str());
        let mut canonicals = BTreeSet::new();
        let mut names = BTreeSet::new();
        for spec in grammar.options {
            assert!(
                canonicals.insert(spec.canonical),
                "duplicate canonical {} for {:?}",
                spec.canonical,
                registration.kind()
            );
            assert!(
                spec.names.contains(&spec.canonical),
                "canonical {} missing from names",
                spec.canonical
            );
            for &name in spec.names {
                assert!(
                    names.insert(name),
                    "duplicate alias {name} for {:?}",
                    registration.kind()
                );
            }
        }
        for &(left, right) in grammar.conflicts {
            assert!(canonicals.contains(left), "unknown conflict {left}");
            assert!(canonicals.contains(right), "unknown conflict {right}");
        }
    }
}

#[test]
fn normalizes_singletons_preserves_repeatables_and_handles_split_and_attached_values() {
    let pi = parse_options(
        AgentKind::Pi,
        &[
            "-na".to_owned(),
            "--model=--approve".to_owned(),
            "--model".to_owned(),
            "--approve".to_owned(),
            "-e".to_owned(),
            "first.ts".to_owned(),
            "--extension=second.ts".to_owned(),
            "--no-approve".to_owned(),
        ],
    )
    .expect("valid pi options");
    assert_eq!(
        flatten_options(&pi, false),
        [
            "--no-approve",
            "--model",
            "--approve",
            "--extension",
            "first.ts",
            "--extension",
            "second.ts",
        ]
    );
    assert_eq!(
        flatten_options(&pi, true),
        ["--no-approve", "--model", "--approve"]
    );

    let codex = parse_options(
        AgentKind::Codex,
        &[
            "-mgpt-5".to_owned(),
            "--model=gpt-5".to_owned(),
            "-ca=1".to_owned(),
            "--config".to_owned(),
            "b=2".to_owned(),
        ],
    )
    .expect("valid codex options");
    assert_eq!(
        flatten_options(&codex, false),
        ["--model", "gpt-5", "--config", "a=1", "--config", "b=2"]
    );

    let claude = parse_options(
        AgentKind::Claude,
        &[
            "-d=hooks,mcp".to_owned(),
            "--debug=hooks,mcp".to_owned(),
            "--allowedTools".to_owned(),
            "Read".to_owned(),
        ],
    )
    .expect("valid claude options");
    assert_eq!(
        flatten_options(&claude, false),
        ["--debug=hooks,mcp", "--allowed-tools", "Read"]
    );
}

#[test]
fn rejects_conflicts_owned_options_forbidden_options_and_bad_arity() {
    let cases: &[(AgentKind, &[&str])] = &[
        (AgentKind::Codex, &["-m", "gpt-5", "--model", "gpt-4"]),
        (AgentKind::Codex, &["-C", "/tmp"]),
        (AgentKind::Codex, &["-C/tmp"]),
        (AgentKind::Codex, &["--cd=/tmp"]),
        (AgentKind::Codex, &["resume", "abc"]),
        (AgentKind::Codex, &["-c"]),
        (AgentKind::Claude, &["--session-id", "abc"]),
        (AgentKind::Claude, &["--resume", "abc"]),
        (AgentKind::Claude, &["-r"]),
        (AgentKind::Claude, &["--bare"]),
        (AgentKind::Claude, &["--safe-mode"]),
        (AgentKind::Claude, &["--restricted"]),
        (AgentKind::Claude, &["--chrome", "--no-chrome"]),
        (
            AgentKind::Claude,
            &[
                "--append-system-prompt",
                "a",
                "--append-system-prompt-file",
                "b",
            ],
        ),
        (AgentKind::Claude, &["--verbose=true"]),
        (AgentKind::Claude, &["--debug=a", "-d=b"]),
        (AgentKind::Claude, &["--debug", "hooks"]),
        (AgentKind::Claude, &["--unknown-flag"]),
        (AgentKind::Claude, &["--version"]),
        (AgentKind::Claude, &["--help"]),
        (AgentKind::OpenCode, &["--pure"]),
        (AgentKind::OpenCode, &["--auto"]),
        (AgentKind::OpenCode, &["--agent", "other"]),
        (AgentKind::OpenCode, &["--session", "s1"]),
        (AgentKind::OpenCode, &["--prompt", "hi"]),
        (AgentKind::OpenCode, &["--dir", "/tmp"]),
        (AgentKind::OpenCode, &["run", "hi"]),
        (AgentKind::Pi, &["--approve"]),
        (AgentKind::Pi, &["-a"]),
        (AgentKind::Pi, &["--no-approve=true"]),
        (AgentKind::Pi, &["--session-id", "s1"]),
        (AgentKind::Pi, &["--agent-dir", "/tmp"]),
        (AgentKind::Pi, &["--session-dir", "/tmp"]),
        (AgentKind::Pi, &["--api-key", "secret"]),
        (AgentKind::Pi, &["-nfoo"]),
        (AgentKind::Pi, &["--model"]),
        (AgentKind::Pi, &["--"]),
        (AgentKind::Pi, &["-"]),
    ];
    for &(kind, raw_args) in cases {
        let args = raw_args.iter().map(ToString::to_string).collect::<Vec<_>>();
        let error = parse_options(kind, &args)
            .expect_err(&format!("expected rejection for {kind:?} {raw_args:?}"));
        let message = error.to_string();
        assert!(!message.contains("secret"), "{message}");
        assert!(!message.contains("gpt-5"), "{message}");
    }
}
