use super::watch::WatchedLaunch;
use crate::agent::AgentKind;
use crate::ownership::model::TuiId;
use std::os::unix::fs::PermissionsExt as _;

#[test]
fn refusal_uses_the_actual_hook_format_and_never_forgets_a_newer_report() {
    for frontend in AgentKind::ALL {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let launch = WatchedLaunch {
            tui_id: TuiId::new(),
            nonce: "nonce-1".to_owned(),
            frontend,
            lifecycle_dir: home.path().to_path_buf(),
        };
        let path = home.path().join("binding-refused.json");
        let write = |nonce: &str, id: &str, reason: &str| {
            let tmp = home.path().join("next.json");
            std::fs::write(
                &tmp,
                serde_json::json!({"launch_nonce":nonce,"session_id":id,"reason":reason})
                    .to_string(),
            )
            .unwrap();
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).unwrap();
            std::fs::rename(tmp, &path).unwrap();
        };
        assert!(launch.refusal().is_none());
        for (nonce, id, reason) in [
            ("foreign", "held", "conflict"),
            ("nonce-1", "", "conflict"),
            ("nonce-1", "held", "unknown"),
        ] {
            write(nonce, id, reason);
            assert!(launch.refusal().is_none());
        }
        write("nonce-1", "held", "conflict");
        let previous = launch.refusal().unwrap();
        assert_eq!(previous.conversation.frontend, frontend);
        assert_eq!(previous.conversation.native_id, "held");
        assert!(!previous.unavailable);
        write("nonce-1", "held", "conflict");
        launch.forget(&previous);
        assert!(
            launch.refusal().is_some(),
            "same payload, different publication"
        );
        let current = launch.refusal().unwrap();
        launch.forget(&current);
        assert!(launch.refusal().is_none());
        write("nonce-1", "held", "unavailable");
        assert!(launch.refusal().unwrap().unavailable);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(launch.refusal().is_none());
    }
}
