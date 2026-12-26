use serde_json::json;

use super::{acknowledge_bypass, resolve_claude_settings};
use crate::agent::HookLayout;

#[test]
fn acknowledge_bypass_never_elevates_plain_or_forbidden_modes() {
    assert_eq!(acknowledge_bypass(false, false), Ok(false));
    assert_eq!(acknowledge_bypass(false, true), Ok(false));
    assert_eq!(acknowledge_bypass(true, false), Ok(true));
    assert!(acknowledge_bypass(true, true).is_err());
}

#[test]
fn plain_claude_omits_skip_dangerous_prompt_while_selected_bypass_sets_it_when_allowed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let plain = resolve_claude_settings(&[], temp.path(), None, None, HookLayout::Private)
        .expect("plain claude resolves");
    assert!(!plain.skip_dangerous_prompt);
    assert!(plain.overlay.get("skipDangerousModePermissionPrompt").is_none());
    assert_eq!(plain.setting_sources, "user");

    let bypass = resolve_claude_settings(
        &["--dangerously-skip-permissions".to_owned()],
        temp.path(),
        None,
        None,
        HookLayout::Private,
    )
    .expect("bypass claude resolves");
    assert!(bypass.skip_dangerous_prompt);
    assert_eq!(
        bypass.overlay.get("skipDangerousModePermissionPrompt"),
        Some(&json!(true))
    );

    // Managed disableBypassPermissionsMode = "disable" blocks bypass selection.
    let managed = json!({"permissions": {"disableBypassPermissionsMode": "disable"}});
    assert!(
        resolve_claude_settings(
            &["--dangerously-skip-permissions".to_owned()],
            temp.path(),
            None,
            Some(&managed),
            HookLayout::Private,
        )
        .is_err()
    );
}

#[test]
fn settings_resolution_preserves_denials_respects_setting_sources_and_blocks_disabled_hooks_and_secrets()
{
    let temp = tempfile::tempdir().expect("tempdir");

    // Excluded user source in --setting-sources is not re-enabled.
    let no_user = resolve_claude_settings(
        &["--setting-sources".to_owned(), "project".to_owned()],
        temp.path(),
        None,
        None,
        HookLayout::Private,
    )
    .expect("no-user resolves");
    assert_eq!(no_user.setting_sources, "");

    // User restrictions (deny/ask) are carried into overlay.
    let user = json!({"permissions": {"deny": ["Bash(rm:*)"], "ask": ["Edit"]}});
    let with_user =
        resolve_claude_settings(&[], temp.path(), Some(&user), None, HookLayout::Private)
            .expect("with user restrictions");
    assert_eq!(
        with_user.overlay["permissions"]["deny"],
        json!(["Bash(rm:*)"])
    );

    // Disabled hooks in managed/user/CLI settings fail closed.
    let disabled = json!({"disableAllHooks": true});
    assert!(
        resolve_claude_settings(&[], temp.path(), Some(&disabled), None, HookLayout::Private)
            .is_err()
    );

    // Secret-bearing --settings file is refused rather than copied into overlay.
    let secret_file = temp.path().join("secret.json");
    std::fs::write(&secret_file, r#"{"apiKeyHelper":"echo secret-token"}"#).unwrap();
    assert!(
        resolve_claude_settings(
            &["--settings".to_owned(), "secret.json".to_owned()],
            temp.path(),
            None,
            None,
            HookLayout::Private,
        )
        .is_err()
    );
}

#[test]
fn claude_needs_2_1_345_or_later_in_one_official_version_record() {
    use crate::agent::claude::probe::verify_supported_build;

    for version in ["2.1.345", "2.1.346", "2.1.358", "2.2.0", "3.0.0"] {
        assert_eq!(
            verify_supported_build(&format!("{version} (Claude Code)\n")).as_deref(),
            Ok(version)
        );
    }
    for version in ["2.1.196", "2.1.344", "2.0.999", "1.9.999"] {
        assert!(verify_supported_build(&format!("{version} (Claude Code)\n")).is_err());
    }
    assert!(verify_supported_build("wrapper\n2.1.345 (Claude Code)\n").is_err());
    assert!(verify_supported_build("2.1.345\n").is_err());
}

#[test]
fn d24_option_aware_precedence_and_bounded_cli_settings_reads() {
    use std::process::Command;

    let temp = tempfile::tempdir().expect("tempdir");

    // 1. Default / allow-only user settings: no bypass acknowledgement.
    let allow_only = json!({"permissions": {"allow": ["Read"], "defaultMode": "default"}});
    let res = resolve_claude_settings(&[], temp.path(), Some(&allow_only), None, HookLayout::Private)
        .expect("allow-only resolves");
    assert!(!res.skip_dangerous_prompt);

    // 2. Non-bypass CLI override beats user defaultMode=bypassPermissions and earlier --dangerously-skip-permissions.
    let user_bypass = json!({"permissions": {"defaultMode": "bypassPermissions"}});
    let overridden_by_cli = resolve_claude_settings(
        &[
            "--dangerously-skip-permissions".to_owned(),
            "--permission-mode".to_owned(),
            "default".to_owned(),
        ],
        temp.path(),
        Some(&user_bypass),
        None,
        HookLayout::Private,
    )
    .expect("non-bypass CLI override resolves");
    assert!(!overridden_by_cli.skip_dangerous_prompt);

    // Higher-precedence CLI --settings defaultMode="default" overrides user defaultMode="bypassPermissions".
    let overridden_by_layer = resolve_claude_settings(
        &[
            "--settings".to_owned(),
            r#"{"permissions":{"defaultMode":"default"}}"#.to_owned(),
        ],
        temp.path(),
        Some(&user_bypass),
        None,
        HookLayout::Private,
    )
    .expect("non-bypass layer override resolves");
    assert!(!overridden_by_layer.skip_dangerous_prompt);

    // 3. Option-looking data (after --append-system-prompt or after `--`) is NOT treated as bypass selection.
    let option_data = resolve_claude_settings(
        &[
            "--append-system-prompt".to_owned(),
            "--dangerously-skip-permissions".to_owned(),
            "--".to_owned(),
            "--dangerously-skip-permissions".to_owned(),
        ],
        temp.path(),
        None,
        None,
        HookLayout::Private,
    )
    .expect("option-looking data resolves");
    assert!(!option_data.skip_dangerous_prompt);

    // 4. Symlink and FIFO --settings paths are rejected without blocking.
    let target = temp.path().join("real.json");
    std::fs::write(&target, r#"{"permissions":{"defaultMode":"default"}}"#).unwrap();
    let link = temp.path().join("link.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(
        resolve_claude_settings(
            &["--settings".to_owned(), "link.json".to_owned()],
            temp.path(),
            None,
            None,
            HookLayout::Private,
        )
        .is_err()
    );

    let fifo = temp.path().join("pipe.json");
    assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    assert!(
        resolve_claude_settings(
            &["--settings".to_owned(), "pipe.json".to_owned()],
            temp.path(),
            None,
            None,
            HookLayout::Private,
        )
        .is_err()
    );
}
