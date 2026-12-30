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

fn receipt(launch: &WatchedLaunch, id: &str, revision: i64) -> serde_json::Value {
    serde_json::json!({
        "schema_version": 1, "tui_id": launch.tui_id.to_string(),
        "launch_nonce": launch.nonce, "frontend": launch.frontend.as_str(),
        "session_id": id, "revision": revision
    })
}

fn publish_receipt(launch: &WatchedLaunch, value: &serde_json::Value) {
    let path = launch.lifecycle_dir.join("binding-receipt.json");
    std::fs::write(&path, value.to_string()).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn a_free_conversation_judgment_rechecks_the_report_and_receipt_after_reaping() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let mine = owned::ownership(home.path(), "brain", true, std::process::id());
    let lifecycle_dir = home.path().join("launch");
    std::fs::create_dir(&lifecycle_dir).unwrap();
    std::fs::set_permissions(&lifecycle_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let launch = WatchedLaunch {
        tui_id: mine.tui_id(),
        nonce: "mine".into(),
        frontend: AgentKind::Codex,
        lifecycle_dir,
    };
    notice(&launch, "held", "conflict");
    let prior = launch.refusal().unwrap();
    assert!(
        judge(&mine, &launch, || {
            // Replace the publication with an identical payload.
            std::fs::rename(
                launch.lifecycle_dir.join("binding-refused.json"),
                launch.lifecycle_dir.join("first-refusal.json"),
            )
            .unwrap();
            notice(&launch, "held", "conflict");
            Ok(())
        })
        .is_none()
    );
    assert_ne!(launch.refusal().unwrap(), prior);
    assert!(
        judge(&mine, &launch, || {
            publish_receipt(&launch, &receipt(&launch, "new", 2));
            Ok(())
        })
        .is_none()
    );
    assert!(launch.was_refused());
    assert_eq!(launch.bound().unwrap().conversation.native_id, "new");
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
        let mut lease = claim(&mine, "mine", "ours");
        lease.mark_spawning().unwrap();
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
        assert!(judge(&mine, &launch, || Ok(())).is_none());
        notice(&launch, "held", "conflict");
        let reason = judge(&mine, &launch, || Ok(())).unwrap().1;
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
        assert_eq!(judge(&mine, &launch, || Ok(())).unwrap().1, Stop::FreeNow);
        notice(&launch, "nobody", "unavailable");
        assert_eq!(
            judge(&mine, &launch, || Ok(())).unwrap().1,
            Stop::Unprotected
        );
        let revision = record.launch("mine").unwrap().unwrap().launch.revision;
        publish_receipt(&launch, &receipt(&launch, "ours", revision));
        for reason in ["conflict", "unavailable"] {
            notice(&launch, "ours", reason);
            assert!(judge(&mine, &launch, || Ok(())).is_none());
            assert!(!launch.was_refused());
        }
        // Only a refused switch stops a launch when the record is lost.
        std::fs::remove_file(&mine.record_file().path).unwrap();
        assert!(judge(&mine, &launch, || Ok(())).is_none());
        notice(&launch, "new", "unavailable");
        assert_eq!(
            judge(&mine, &launch, || Ok(())).unwrap().1,
            Stop::Unprotected
        );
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
        let stop = judge(&mine, &launch, || Ok(())).unwrap().1;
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
    let workspace = super::super::test_support::workspace(home.path());
    let mut refusals = Refusals::default();
    refusals.judging.push((handle, launch.clone(), worker));
    assert!(refusals.poll(Some(&mine), &workspace, &launches).is_empty());
    assert!(launch.was_refused());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let checked = refusals.poll(Some(&mine), &workspace, &launches);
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

#[test]
fn a_completed_switch_stays_bound_after_a_rename_and_delayed_start_time() {
    use crate::ownership::{model::NativeConversation, schema::Record};

    for frontend in AgentKind::ALL {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let mine = owned::ownership(home.path(), "brain", true, std::process::id());
        let mut identity = owned::identity("mine", "old", SessionRole::Additional);
        identity.instance_id = Some("tab".into());
        identity.frontend = frontend;
        let mut lease = mine.claim(identity).unwrap();
        lease.mark_spawning().unwrap();
        let mut record = Record::open(home.path(), owned::BOOT).unwrap();
        assert!(record.record_agent(mine.tui_id(), "mine", 77).unwrap());
        let directory = tempfile::tempdir_in("/tmp").unwrap();
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let launch = WatchedLaunch {
            tui_id: mine.tui_id(),
            nonce: "mine".into(),
            frontend,
            lifecycle_dir: directory.path().to_owned(),
        };
        let next = NativeConversation {
            frontend,
            native_id: "new".into(),
        };
        record.add_claim(&next, "mine").unwrap();
        let snapshot = record.launch("mine").unwrap().unwrap().launch;
        publish_receipt(&launch, &receipt(&launch, "new", snapshot.revision));
        assert!(
            record
                .settle_rotation(mine.tui_id(), &snapshot, &launch.bound().unwrap())
                .unwrap()
        );

        mine.rename("tab", "Renamed").unwrap();
        notice(&launch, "new", "conflict");
        assert!(
            judge(&mine, &launch, || Ok(())).is_none(),
            "rename lost binding proof"
        );
        assert!(!launch.was_refused());

        record
            .record_start_time(mine.tui_id(), "mine", 77, "later")
            .unwrap();
        notice(&launch, "new", "unavailable");
        assert!(
            judge(&mine, &launch, || Ok(())).is_none(),
            "start time lost binding proof"
        );
        assert!(!launch.was_refused());
    }
}

#[test]
fn a_binding_failure_needs_exact_current_proof_even_when_the_claim_is_ours() {
    use crate::ownership::schema::Record;
    for frontend in AgentKind::ALL {
        for role in [
            SessionRole::Main,
            SessionRole::Additional,
            SessionRole::Skill,
            SessionRole::Email,
            SessionRole::Sms,
        ] {
            let home = tempfile::tempdir_in("/tmp").unwrap();
            let mine = owned::ownership(home.path(), "brain", true, std::process::id());
            let mut identity = owned::identity("mine", "old", role);
            identity.frontend = frontend;
            let mut lease = mine.claim(identity).unwrap();
            lease.mark_spawning().unwrap();
            let directory = tempfile::tempdir_in("/tmp").unwrap();
            std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))
                .unwrap();
            let launch = WatchedLaunch {
                tui_id: mine.tui_id(),
                nonce: "mine".into(),
                frontend,
                lifecycle_dir: directory.path().to_owned(),
            };
            let mut record = Record::open(home.path(), owned::BOOT).unwrap();
            let conversation = crate::ownership::model::NativeConversation {
                frontend,
                native_id: "new".into(),
            };
            record.add_claim(&conversation, "mine").unwrap();
            let revision = record.launch("mine").unwrap().unwrap().launch.revision;
            let failure = serde_json::json!({"launch_nonce":"mine", "session_id":"new",
                "reason":"binding-failed", "previous_revision":revision - 1, "revision":revision});
            let refusal_path = directory.path().join("binding-refused.json");
            for reason in ["unavailable", "conflict"] {
                notice(&launch, "new", reason);
                assert_eq!(
                    judge(&mine, &launch, || Ok(())).expect(reason).1,
                    Stop::Unprotected
                );
            }
            std::fs::write(&refusal_path, failure.to_string()).unwrap();
            let (checked, reason) = judge(&mine, &launch, || Ok(())).expect("failure must stop");
            assert_eq!(reason, Stop::Unprotected);
            assert!(launch.still_refused(&checked));
            let proof = receipt(&launch, "new", revision);
            for (key, wrong) in [
                ("revision", serde_json::json!(revision - 1)),
                ("revision", serde_json::json!(revision + 1)),
                ("session_id", serde_json::json!("old")),
                ("launch_nonce", serde_json::json!("other")),
                ("tui_id", serde_json::json!("other")),
                ("schema_version", serde_json::json!(2)),
            ] {
                let mut invalid = proof.clone();
                invalid[key] = wrong;
                publish_receipt(&launch, &invalid);
                assert_eq!(
                    judge(&mine, &launch, || Ok(())).expect(key).1,
                    Stop::Unprotected
                );
            }
            publish_receipt(&launch, &proof);
            assert!(!launch.still_refused(&checked));
            assert!(judge(&mine, &launch, || Ok(())).is_none());
            assert!(!launch.was_refused());

            // A newer switch finished, including the post-receipt bind.
            std::fs::write(&refusal_path, failure.to_string()).unwrap();
            std::fs::set_permissions(&refusal_path, std::fs::Permissions::from_mode(0o600))
                .unwrap();
            let next = crate::ownership::model::NativeConversation {
                frontend,
                native_id: "later".into(),
            };
            record.add_claim(&next, "mine").unwrap();
            let snapshot = record.launch("mine").unwrap().unwrap().launch;
            publish_receipt(&launch, &receipt(&launch, "later", snapshot.revision));
            assert!(
                record
                    .settle_rotation(mine.tui_id(), &snapshot, &launch.bound().unwrap())
                    .unwrap()
            );
            assert!(judge(&mine, &launch, || Ok(())).is_none());
            assert!(!launch.was_refused());
        }
    }
}
