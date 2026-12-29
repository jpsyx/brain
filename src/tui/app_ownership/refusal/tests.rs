use super::*;
use crate::agent::AgentKind;
use crate::ownership::{model::SessionRole, test_support as owned};
use std::os::unix::fs::PermissionsExt as _;

fn notice(launch: &WatchedLaunch, id: &str, reason: &str) {
    let path = launch.lifecycle_dir.join("binding-refused.json");
    std::fs::write(
        &path,
        serde_json::json!({"launch_nonce":launch.nonce,"session_id":id,"reason":reason})
            .to_string(),
    )
    .unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn the_record_decides_refusals_for_all_frontends_and_keeps_live_owners() {
    for frontend in AgentKind::ALL {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let other = owned::ownership(home.path(), "family", true, std::process::id());
        let claim = |ownership: &Ownership, nonce, id| {
            let mut identity = owned::identity(nonce, id, SessionRole::Main);
            identity.frontend = frontend;
            ownership.claim(identity).unwrap()
        };
        let _mine = claim(&mine, "mine", "ours");
        let _other = claim(&other, "other", "held");
        let dir = home.path().join("launch");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let launch = WatchedLaunch {
            tui_id: mine.tui_id(),
            nonce: "mine".into(),
            frontend,
            lifecycle_dir: dir,
        };
        assert!(judge(&mine, &launch).is_none());
        notice(&launch, "held", "conflict");
        let reason = judge(&mine, &launch).unwrap().1;
        assert_eq!(
            reason,
            Stop::OpenElsewhere {
                workspace: "family".into(),
                title: "other tab".into()
            }
        );
        let record = crate::ownership::schema::Record::open(home.path(), owned::BOOT).unwrap();
        assert_eq!(record.contents().unwrap().owners.len(), 2);
        notice(&launch, "nobody", "conflict");
        assert_eq!(judge(&mine, &launch).unwrap().1, Stop::FreeNow);
        notice(&launch, "nobody", "unavailable");
        assert_eq!(judge(&mine, &launch).unwrap().1, Stop::Unprotected);
        notice(&launch, "ours", "conflict");
        assert!(judge(&mine, &launch).is_none());
        assert!(!launch.was_refused());
        // Only a refused switch stops a launch when the record is lost.
        std::fs::remove_file(&mine.record_file().path).unwrap();
        assert!(judge(&mine, &launch).is_none());
        notice(&launch, "new", "unavailable");
        assert_eq!(judge(&mine, &launch).unwrap().1, Stop::Unprotected);
    }
}

#[test]
fn leftovers_are_cleared_only_when_proven_stopped() {
    for protected in [false, true] {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let other = owned::ended(home.path(), "family");
        let _mine = mine
            .claim(owned::identity("mine", "ours", SessionRole::Main))
            .unwrap();
        let mut lease = other
            .claim(owned::identity("other", "held", SessionRole::Main))
            .unwrap();
        if protected {
            lease.mark_spawning().unwrap();
        }
        let dir = home.path().join("launch");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let launch = WatchedLaunch {
            tui_id: mine.tui_id(),
            nonce: "mine".into(),
            frontend: AgentKind::Codex,
            lifecycle_dir: dir,
        };
        notice(&launch, "held", "conflict");
        let stop = judge(&mine, &launch).unwrap().1;
        assert_eq!(
            stop,
            if protected {
                Stop::Protected {
                    address: "codex held".into(),
                }
            } else {
                Stop::LeftBehind
            }
        );
        assert!(stop.text(true).contains(if protected {
            "brain server release codex held"
        } else {
            "Reopen the previous conversation, then switch again"
        }));
    }
}

#[test]
fn a_disconnected_refusal_check_retries_without_treating_the_file_as_authority() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let mine = owned::ownership(home.path(), "brain", true, std::process::id());
    let other = owned::ownership(home.path(), "family", true, std::process::id());
    let _claim = other
        .claim(owned::identity("other", "held", SessionRole::Main))
        .unwrap();
    let directory = home.path().join("launch");
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let launch = WatchedLaunch {
        tui_id: mine.tui_id(),
        nonce: "mine".into(),
        frontend: AgentKind::Codex,
        lifecycle_dir: directory,
    };
    notice(&launch, "held", "conflict");
    let handle = crate::tui::model::SessionHandle {
        tab: crate::tui::model::BrainTab::Main,
        generation: 1,
    };
    let launches = [(handle, launch.clone())];
    let (sender, worker) = std::sync::mpsc::channel();
    drop(sender);
    let mut refusals = Refusals::default();
    refusals.judging.push((handle, launch.clone(), worker));
    assert!(refusals.poll(Some(&mine), &launches).is_empty());
    assert!(launch.was_refused());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let checked = refusals.poll(Some(&mine), &launches);
        if !checked.is_empty() {
            assert_eq!(checked.len(), 1);
            assert_eq!(checked[0].handle, handle);
            assert!(matches!(checked[0].reason, Stop::OpenElsewhere { .. }));
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "refusal check never retried"
        );
        std::thread::yield_now();
    }
}
