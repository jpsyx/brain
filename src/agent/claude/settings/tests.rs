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
fn private_profile_build_gate_requires_exact_2_1_345_and_rejects_multiline_or_other_versions() {
    use crate::agent::claude::probe::verify_private_profile_build;

    assert_eq!(
        verify_private_profile_build("2.1.345 (Claude Code)\n").as_deref(),
        Ok("2.1.345")
    );
    assert!(verify_private_profile_build("2.1.196 (Claude Code)\n").is_err());
    assert!(verify_private_profile_build("2.1.346 (Claude Code)\n").is_err());
    assert!(verify_private_profile_build("wrapper\n2.1.345 (Claude Code)\n").is_err());
    assert!(verify_private_profile_build("2.1.345\n").is_err());
}
