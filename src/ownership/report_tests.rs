use super::decision::{AgentLife, TuiLife, Unproven};
use super::model::{AgentProcess, LaunchRow, LaunchState, Owner, SessionRole, TuiId, TuiRow};
use super::report::{Activity, RecordState, Registered, Report, ServerView, build, render};
use super::schema::{ownership_dir, record_path};
use super::store::Contents;
use super::test_support::{BOOT, computer, identity, ownership};
use crate::agent::AgentKind;
use crate::theme::Theme;

#[test]
fn damaged_claim_storage_is_unknown_to_status_and_receiver_projection() {
    for (name, sql) in super::claim_storage_tests::damage() {
        let home = tempfile::tempdir().unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let _lease = mine
            .claim(identity("original", "conversation", SessionRole::Main))
            .unwrap();
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch(sql).unwrap();
        let before = std::fs::read(&mine.record_file().path).unwrap();
        let host = computer(home.path());
        assert_eq!(
            host.report(&ServerView::NotRunning, &|_| true).record,
            RecordState::Damaged,
            "{name}"
        );
        assert!(
            matches!(
                host.receiver_owner("brain-id", true, &|_| Some(true)),
                Err(crate::ownership::schema::RecordError::Damaged(_))
            ),
            "{name}"
        );
        assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);
    }
}

fn tui(id: &str, workspace: &str) -> TuiRow {
    TuiRow {
        tui_id: TuiId::parse(&format!("{id}-0000-4000-8000-000000000000")).unwrap(),
        workspace_id: format!("{workspace}-id"),
        workspace_name: workspace.to_owned(),
        brain_version: "0.125.0".to_owned(),
        process: AgentProcess {
            pid: 5120,
            started: None,
        },
        live_lock: workspace.to_owned(),
        started_at: 1,
        superseded: false,
    }
}

fn owner(tui: &TuiRow, role: SessionRole, title: &str, id: Option<&str>) -> Owner {
    Owner {
        launch: LaunchRow {
            launch_nonce: "0123456789".to_owned(),
            tui_id: tui.tui_id,
            workspace_id: tui.workspace_id.clone(),
            instance_id: None,
            tab_title: title.to_owned(),
            role,
            frontend: AgentKind::Codex,
            native_id: id.map(str::to_owned),
            state: LaunchState::Running,
            agent: None,
            revision: 1,
        },
        tui: tui.clone(),
    }
}

fn live(tui: &TuiRow) -> Registered {
    Registered {
        tui_id: tui.tui_id.to_string(),
        receiver_enabled: true,
    }
}

fn report(contents: &Contents, server: &ServerView) -> Report {
    let life = |tui: &TuiRow| {
        if tui.live_lock == "gone" {
            TuiLife::Gone
        } else {
            TuiLife::Live
        }
    };
    let agent = |_: &Owner| AgentLife::Unproven(Unproven::NoProcessRecorded);
    build(contents, server, &life, &agent, &|_| true)
}

#[test]
fn the_whole_screen() {
    let (brain, family) = (tui("7f3a5c21", "brain"), tui("b2104e9d", "family"));
    let gone = tui("dddddddd", "gone");
    let contents = Contents {
        tuis: vec![family.clone(), brain.clone(), gone.clone()],
        owners: vec![
            owner(
                &brain,
                SessionRole::Main,
                "Main",
                Some("3c9e1b52-6f0e-4a55-9a51-0d2f6f1f6f11"),
            ),
            owner(&brain, SessionRole::Additional, "brain-abc", None),
            owner(
                &brain,
                SessionRole::Email,
                "Email",
                Some("88aa40d1-0a8f-4f8e-9d0e-6c1b1b2f3a44"),
            ),
            owner(&gone, SessionRole::Main, "Main", None),
        ],
    };
    let live = vec![live(&brain), live(&family)];
    let report = report(
        &contents,
        &ServerView::Running {
            pid: 4211,
            live,
            omitted: false,
        },
    );
    assert_eq!(
        render(&report, Theme::dark(false)),
        "\
Brain server  running
Process       4211
Live TUIs     2

brain
  TUI 7f3a5c21  process 5120, Brain 0.125.0
    Receiver    on, answering an email
    Main        codex   3c9e1b52-6f0e-4a55-9a51-0d2f6f1f6f11  running
    Additional  codex   not known yet                         running   \"brain-abc\"
    Email       codex   88aa40d1-0a8f-4f8e-9d0e-6c1b1b2f3a44  running

family
  TUI b2104e9d  process 5120, Brain 0.125.0
    Receiver    on, idle
    No open sessions

Needs attention
  gone  codex  not known yet
    Its TUI ended while starting it. Restarting this computer clears it.
    Check it with: brain server release codex launch:01234567"
    );
}

#[test]
fn a_tui_without_a_registration_waits_for_the_server() {
    let brain = tui("7f3a5c21", "brain");
    let contents = Contents {
        tuis: vec![brain],
        owners: Vec::new(),
    };
    for (server, registered, receiver) in [
        (
            ServerView::NotRunning,
            Some(false),
            Activity::WaitingForServer,
        ),
        (
            ServerView::DifferentVersion { pid: 9 },
            None,
            Activity::Idle,
        ),
        (
            ServerView::Running {
                pid: 9,
                live: vec![],
                omitted: true,
            },
            None,
            Activity::Idle,
        ),
    ] {
        let report = report(&contents, &server);
        assert_eq!(
            (report.tuis[0].registered, report.tuis[0].receiver),
            (registered, receiver)
        );
    }
}

#[test]
fn json_is_stable_and_names_unknown_ids_as_null() {
    let brain = tui("7f3a5c21", "brain");
    let contents = Contents {
        tuis: vec![brain.clone()],
        owners: vec![owner(&brain, SessionRole::Sms, "SMS", None)],
    };
    let report = report(&contents, &ServerView::NotRunning);
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        serde_json::json!({
            "schema_version": 1,
            "server": { "state": "not-running", "pid": null },
            "record": "readable",
            "tuis": [{
                "workspace": "brain",
                "workspace_id": "brain-id",
                "tui_id": "7f3a5c21-0000-4000-8000-000000000000",
                "pid": 5120,
                "brain_version": "0.125.0",
                "registered": false,
                "receiver": "answering-sms",
                "sessions": [{
                    "role": "sms",
                    "title": "SMS",
                    "frontend": "codex",
                    "session_id": null,
                    "state": "running"
                }]
            }],
            "needs_attention": []
        })
    );
}

#[test]
fn receiver_owner_requires_its_own_registration_and_keeps_incomplete_lists_unknown() {
    let home = tempfile::tempdir().unwrap();
    let computer = computer(home.path());
    let live = ownership(home.path(), "brain", true, std::process::id());
    let id = live.tui_id();
    let owner = |registered: &dyn Fn(TuiId) -> Option<bool>| {
        computer
            .receiver_owner("brain-id", true, registered)
            .unwrap()
            .unwrap()
    };
    assert_eq!(owner(&|_| Some(false)).activity, Activity::WaitingForServer);
    assert_eq!(owner(&|found| Some(found == id)).activity, Activity::Idle);
    assert_eq!(owner(&|_| None).activity, Activity::Unknown);
}

#[test]
fn a_machine_without_a_record_or_with_an_unusable_one_is_reported_and_left_alone() {
    let home = tempfile::tempdir().unwrap();
    let computer = computer(home.path());
    let shown = || {
        let report = computer.report(&ServerView::NotRunning, &|_| true);
        (report.record, render(&report, Theme::dark(false)))
    };
    let (state, text) = shown();
    assert_eq!(state, RecordState::Readable);
    assert_eq!(text, "Brain server  not running\nLive TUIs     0");
    assert!(!ownership_dir(home.path()).exists());

    let live = ownership(home.path(), "brain", true, std::process::id());
    let owner = |enabled, registered| {
        computer
            .receiver_owner("brain-id", enabled, &|_| Some(registered))
            .unwrap()
            .map(|owner| (owner.tui_id, owner.activity))
    };
    let id = live.tui_id();
    assert_eq!(owner(true, true), Some((id, Activity::Idle)));
    assert_eq!(owner(true, false), Some((id, Activity::WaitingForServer)));
    assert_eq!(owner(false, true), Some((id, Activity::Off)));
    let _run = live
        .claim(identity("one", "a", SessionRole::Email))
        .unwrap();
    assert_eq!(owner(true, true), Some((id, Activity::AnsweringEmail)));
    assert_eq!(
        computer
            .receiver_owner("other", true, &|_| Some(true))
            .unwrap(),
        None
    );

    // A lock that cannot be checked is not a lock that is free.
    let mut unsure = computer.clone();
    unsure.lock_held = |_, _| None;
    assert!(matches!(
        unsure.receiver_owner("brain-id", true, &|_| Some(true)),
        Err(crate::ownership::schema::RecordError::Unavailable(_))
    ));
    assert_eq!(
        unsure
            .receiver_owner("other", true, &|_| Some(true))
            .unwrap(),
        None
    );

    let path = record_path(home.path(), BOOT);
    for loss in super::test_support::IdentityLoss::ALL {
        loss.apply(home.path());
        let before = std::fs::read(&path).unwrap();
        let (state, text) = shown();
        assert_eq!(state, RecordState::Lost, "{loss:?}");
        assert!(text.contains("no other one can start until you restart this computer"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        super::test_support::restore_identity(home.path());
        assert_ne!(shown().0, RecordState::Lost, "{loss:?}");
    }

    std::fs::write(
        &path,
        b"not a database, and long enough to be read as one....",
    )
    .unwrap();
    let (state, text) = shown();
    assert_eq!(state, RecordState::Damaged);
    assert!(text.contains("record is damaged. Restart this computer"));
    assert!(std::fs::read(&path).unwrap().starts_with(b"not a database"));

    std::fs::remove_file(&path).unwrap();
    let (state, text) = shown();
    assert_eq!(state, RecordState::Lost);
    assert!(text.contains("no other one can start until you restart this computer"));
    assert!(
        computer
            .receiver_owner("brain-id", true, &|_| Some(true))
            .is_err()
    );
    assert!(!path.exists(), "status must not make a new one");
}

#[test]
fn every_session_state_a_skill_title_and_a_receiver_that_is_off() {
    let brain = tui("7f3a5c21", "brain");
    let states = [
        LaunchState::Claimed,
        LaunchState::Spawning,
        LaunchState::Stopping,
        LaunchState::Reserved,
    ];
    let owners = states
        .into_iter()
        .map(|state| {
            let mut found = owner(&brain, SessionRole::Skill, "triage", None);
            found.launch.state = state;
            found
        })
        .collect();
    let contents = Contents {
        tuis: vec![brain],
        owners,
    };
    let report = build(
        &contents,
        &ServerView::NotRunning,
        &|_| TuiLife::Live,
        &|_| AgentLife::Running,
        &|_| false,
    );
    let text = render(&report, Theme::dark(false));
    assert!(text.contains("\n    Receiver    off\n"), "{text}");
    let rows = text
        .lines()
        .filter(|line| line.starts_with("    Skill"))
        .map(|line| line.split("  ").filter(|part| !part.trim().is_empty()))
        .map(|parts| parts.skip(3).map(str::trim).collect::<Vec<_>>().join(" | "))
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            "starting | \"triage\"",
            "starting | \"triage\"",
            "stopping | \"triage\"",
            "closed, kept for this TUI | \"triage\"",
        ],
        "{text}"
    );
}

#[test]
fn a_server_of_another_version_says_what_to_restart() {
    let report = report(
        &Contents::default(),
        &ServerView::DifferentVersion { pid: 9 },
    );
    assert_eq!(
        render(&report, Theme::dark(false)),
        "Brain server  running a different version\nProcess       9\n\
         Close every Brain TUI, then start Brain again.\nLive TUIs     0"
    );
}

#[test]
fn a_busy_record_is_named_in_place_of_the_tuis() {
    let home = tempfile::tempdir().unwrap();
    let _live = ownership(home.path(), "brain", true, std::process::id());
    let writer = rusqlite::Connection::open(record_path(home.path(), BOOT)).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let report = computer(home.path()).report(&ServerView::NotRunning, &|_| true);
    assert_eq!(report.record, RecordState::Busy);
    assert_eq!(
        render(&report, Theme::dark(false)),
        "Brain server  not running\nBrain's ownership record is busy. Try again."
    );
}
