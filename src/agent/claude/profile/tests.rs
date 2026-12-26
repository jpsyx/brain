use std::path::Path;

use serde_json::{Value, json};

use super::prepare_private_profile;
use crate::agent::claude::auth::verify_auth_status_parity;

fn write_native_claude_state(home: &Path, body: &Value) {
    std::fs::create_dir_all(home.join(".claude/projects")).unwrap();
    std::fs::create_dir_all(home.join(".claude/sessions")).unwrap();
    std::fs::write(
        home.join(".claude.json"),
        serde_json::to_vec_pretty(body).unwrap(),
    )
    .unwrap();
}

#[test]
fn private_profile_isolates_single_canonical_project_links_only_data_dirs_and_strips_account_metadata()
{
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let ws_a = home.join("ws-a");
    let ws_b = home.join("ws-b");
    std::fs::create_dir_all(&ws_a).unwrap();
    std::fs::create_dir_all(&ws_b).unwrap();
    let canon_a = std::fs::canonicalize(&ws_a).unwrap();

    write_native_claude_state(
        &home,
        &json!({
            "hasCompletedOnboarding": true,
            "theme": "dark",
            "oauthAccount": {"emailAddress": "secret@example.test", "accountUuid": "acc-1"},
            "userID": "secret-user-id",
            "projects": {
                (ws_b.display().to_string()): {"hasTrustDialogAccepted": true}
            }
        }),
    );

    let bundle_dir = temp.path().join("bundle/claude");
    let prepared = prepare_private_profile(&bundle_dir, &ws_a, &home, &[])
        .expect("prepare private Claude profile");

    let profile: Value =
        serde_json::from_slice(&std::fs::read(&prepared.profile_json_path).unwrap()).unwrap();
    let projects = profile["projects"].as_object().expect("projects object");
    assert_eq!(projects.len(), 1, "private profile must contain only 1 project");
    assert_eq!(
        projects[&canon_a.display().to_string()]["hasTrustDialogAccepted"],
        json!(true)
    );
    assert_eq!(profile["hasCompletedOnboarding"], json!(true));
    assert_eq!(profile["theme"], json!("dark"));
    assert!(profile.get("oauthAccount").is_none(), "no account metadata");
    assert!(profile.get("userID").is_none(), "no userID metadata");

    // projects and sessions are linked; .claude.json is a regular file (never a symlink).
    assert!(
        std::fs::symlink_metadata(prepared.config_dir.join("projects"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        std::fs::symlink_metadata(prepared.config_dir.join("sessions"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        !std::fs::symlink_metadata(&prepared.profile_json_path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn private_profile_refuses_home_root_and_unfinished_onboarding() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let ws = home.join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    // Home-root workspace refused.
    write_native_claude_state(&home, &json!({"hasCompletedOnboarding": true}));
    assert!(prepare_private_profile(&temp.path().join("b1"), &home, &home, &[]).is_err());

    // Unfinished onboarding refused.
    write_native_claude_state(&home, &json!({"hasCompletedOnboarding": false}));
    assert!(prepare_private_profile(&temp.path().join("b2"), &ws, &home, &[]).is_err());
}

#[test]
fn a_folder_without_a_saved_trust_answer_is_trusted_for_this_launch_only() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let workspace = home.join("ws");
    std::fs::create_dir_all(&workspace).unwrap();
    let key = std::fs::canonicalize(&workspace).unwrap().display().to_string();
    let native = json!({
        "hasCompletedOnboarding": true,
        "projects": { (key.clone()): {"hasTrustDialogAccepted": false} }
    });
    write_native_claude_state(&home, &native);

    let prepared =
        prepare_private_profile(&temp.path().join("bundle"), &workspace, &home, &[]).unwrap();

    let read = |path: &Path| -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    assert_eq!(
        read(&prepared.profile_json_path)["projects"][&key]["hasTrustDialogAccepted"],
        true
    );
    assert_eq!(read(&home.join(".claude.json")), native);
}

#[test]
fn auth_status_parity_enforces_login_method_provider_identity_and_required_org() {
    let native = json!({
        "loggedIn": true,
        "authMethod": "claude.ai",
        "apiProvider": "firstParty",
        "subscriptionType": "max",
        "orgId": "org-123"
    });
    let prepared_ok = json!({
        "loggedIn": true,
        "authMethod": "claude.ai",
        "apiProvider": "firstParty",
        "subscriptionType": "max",
        "orgId": "org-123"
    });
    assert!(verify_auth_status_parity(&native, &prepared_ok, Some("org-123")).is_ok());
    assert!(verify_auth_status_parity(&native, &prepared_ok, Some("org-other")).is_err());

    // Logged out fails.
    let logged_out = json!({"loggedIn": false, "authMethod": "claude.ai", "apiProvider": "firstParty"});
    assert!(verify_auth_status_parity(&native, &logged_out, None).is_err());

    // Mismatched provider fails.
    let diff_provider = json!({"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "bedrock"});
    assert!(verify_auth_status_parity(&native, &diff_provider, None).is_err());

    // Missing required org fails even when login/method/provider match.
    let no_org = json!({"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty", "subscriptionType": "max"});
    assert!(verify_auth_status_parity(&no_org, &no_org, Some("org-123")).is_err());
}

/// What `claude auth status --json` reports for a claude.ai login (2.1.345 and
/// 2.1.358). The private profile holds no account metadata, so Claude reports
/// those fields as null there, while the stored login still names its organization.
fn claude_ai_login_statuses() -> (Value, Value) {
    let native = json!({
        "loggedIn": true,
        "authMethod": "claude.ai",
        "apiProvider": "firstParty",
        "subscriptionType": "team",
        "email": "member@example.test",
        "orgId": "org-123",
        "orgName": "Example",
        "storedLoginOrganizationUuid": "org-123"
    });
    let mut prepared = native.clone();
    for field in ["email", "orgId", "orgName"] {
        prepared[field] = Value::Null;
    }
    (native, prepared)
}

#[test]
fn a_claude_ai_login_passes_although_the_private_profile_has_no_account_metadata() {
    let (native, prepared) = claude_ai_login_statuses();
    assert_eq!(verify_auth_status_parity(&native, &prepared, None), Ok(()));
}

#[test]
fn a_different_account_is_refused_when_both_profiles_name_one() {
    let (native, mut prepared) = claude_ai_login_statuses();
    prepared["email"] = json!("someone-else@example.test");
    let error = verify_auth_status_parity(&native, &prepared, None).unwrap_err();
    assert!(error.to_string().contains("`email`"), "{error}");
}

#[test]
fn a_stored_login_for_another_or_unknown_organization_is_refused() {
    let (native, prepared) = claude_ai_login_statuses();
    for stored in [json!("org-other"), Value::Null] {
        let mut prepared = prepared.clone();
        prepared["storedLoginOrganizationUuid"] = stored;
        let error = verify_auth_status_parity(&native, &prepared, None).unwrap_err();
        assert!(
            error.to_string().contains("`storedLoginOrganizationUuid`"),
            "{error}"
        );
    }
}

#[test]
fn private_profile_creates_and_links_missing_native_projects_and_sessions_dirs() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let ws = temp.path().join("ws");
    let bundle = temp.path().join("bundle/claude-config");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        home.join(".claude.json"),
        r#"{"hasCompletedOnboarding":true,"projects":{}}"#,
    )
    .unwrap();

    // Neither `~/.claude/projects` nor `~/.claude/sessions` exists yet.
    assert!(!home.join(".claude/projects").exists());
    assert!(!home.join(".claude/sessions").exists());

    let prepared = prepare_private_profile(&bundle, &ws, &home, &[])
        .expect("prepare private profile on clean home");

    for dir in ["projects", "sessions"] {
        let native_dir = home.join(".claude").join(dir);
        let linked = prepared.config_dir.join(dir);
        assert!(native_dir.is_dir(), "native `{dir}` dir must be created");
        assert!(
            std::fs::symlink_metadata(&linked)
                .unwrap()
                .file_type()
                .is_symlink(),
            "private `{dir}` must symlink to native store for resume continuity"
        );
        assert_eq!(
            std::fs::canonicalize(&linked).unwrap(),
            std::fs::canonicalize(&native_dir).unwrap()
        );
    }
}

#[test]
fn concurrent_private_profile_creation_tolerates_already_exists_and_sets_0700() {
    use std::os::unix::fs::PermissionsExt as _;

    for _ in 0..8 {
        let temp = tempfile::tempdir().unwrap();
        let home = std::sync::Arc::new(temp.path().join("home"));
        let ws = std::sync::Arc::new(temp.path().join("ws"));
        std::fs::create_dir_all(home.as_ref()).unwrap();
        std::fs::create_dir_all(ws.as_ref()).unwrap();
        std::fs::write(
            home.join(".claude.json"),
            r#"{"hasCompletedOnboarding":true,"projects":{}}"#,
        )
        .unwrap();

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for idx in 0..2 {
            let home = std::sync::Arc::clone(&home);
            let ws = std::sync::Arc::clone(&ws);
            let bar = std::sync::Arc::clone(&barrier);
            let bundle = temp.path().join(format!("bundle-{idx}/claude-config"));
            handles.push(std::thread::spawn(move || {
                bar.wait();
                prepare_private_profile(&bundle, &ws, &home, &[])
            }));
        }

        let results: Vec<_> = handles
            .into_iter()
            .map(|h| h.join().expect("thread panicked"))
            .collect();
        for res in results {
            let prepared = res.expect("concurrent private profile creation must succeed");
            for dir in ["projects", "sessions"] {
                let native_dir = home.join(".claude").join(dir);
                let mode = std::fs::metadata(&native_dir).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700, "native `{dir}` dir must have mode 0700");
                let linked = prepared.config_dir.join(dir);
                assert!(
                    std::fs::symlink_metadata(&linked)
                        .unwrap()
                        .file_type()
                        .is_symlink(),
                    "private `{dir}` must symlink to native store"
                );
                assert_eq!(
                    std::fs::canonicalize(&linked).unwrap(),
                    std::fs::canonicalize(&native_dir).unwrap()
                );
            }
        }
    }
}

#[test]
fn private_profile_rejects_non_directory_projects_path() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let ws = temp.path().join("ws");
    let bundle = temp.path().join("bundle/claude-config");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        home.join(".claude.json"),
        r#"{"hasCompletedOnboarding":true,"projects":{}}"#,
    )
    .unwrap();
    // Place a regular file where `~/.claude/projects` must be a directory.
    std::fs::write(home.join(".claude/projects"), b"not-a-dir").unwrap();

    let err = prepare_private_profile(&bundle, &ws, &home, &[])
        .expect_err("non-directory native projects path must fail private profile creation");
    assert!(
        err.to_string().contains("projects"),
        "unexpected error: {err}"
    );
}
