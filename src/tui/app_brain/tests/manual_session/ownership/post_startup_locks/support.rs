use super::*;
use crate::manual_session::ManualSessionRecord;
use std::os::unix::fs::DirBuilderExt as _;

pub(super) const TARGET: &str = "33333333-3333-4333-8333-333333333333";
const CONTROL: &str = "44444444-4444-4444-8444-444444444444";
type LockRow = (String, String, String, String, String, String, Option<i32>);

pub(super) struct Fixture {
    pub(super) temporary: tempfile::TempDir,
    pub(super) app: App,
    pub(super) mine: Ownership,
    pub(super) agent: Option<owned::Guarded>,
    pub(super) clock: ReceiverClock,
    kind: AgentKind,
    target: LockRow,
    control: LockRow,
    _leases: Vec<crate::ownership::lease::LaunchLease>,
}

impl Fixture {
    pub(super) fn new(kind: AgentKind) -> Self {
        let saved =
            super::super::super::restoration::saved_record("saved-main", TARGET, "Brain", 0);
        Self::with_saved(kind, &saved)
    }

    pub(super) fn with_saved(kind: AgentKind, saved: &ManualSessionRecord) -> Self {
        let temporary = tempfile::tempdir_in("/tmp").unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let prior = test_app(&temporary, &cli, kind);
        let pid = i32::try_from(owned::ended_pid()).unwrap();
        prior
            .services
            .register_fresh_manual_session(saved, pid, &interactive_scope(&prior))
            .unwrap();
        drop(prior);
        let mut app = test_app(&temporary, &cli, kind);
        let home = temporary.path().join("ownership-home");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&home)
            .unwrap();
        let mut tui = owned::tui("family", true, std::process::id());
        tui.workspace_id = app.context.workspace().id().to_string();
        let mine = Ownership::register(owned::computer(&home), tui).unwrap();
        app.services.set_db_ownership_for_test(mine.clone());
        app.context = app.context.with_ownership_for_test(mine.clone());
        let clock = test_clock(&mut app);
        let role = match saved.role {
            ManualSessionRole::Main => SessionRole::Main,
            ManualSessionRole::Additional => SessionRole::Additional,
        };
        let mut target = owned::identity("old-launch", TARGET, role);
        target.frontend = kind;
        target.instance_id = Some(saved.id.as_str().to_owned());
        let mut lease = owned::ended(&mine.home().path, "family-2")
            .claim(target)
            .unwrap();
        let agent = owned::Guarded::start(&mine.home().path, &mut lease, "old-launch");
        let mut control = owned::identity("control-launch", CONTROL, SessionRole::Additional);
        control.frontend = kind;
        control.instance_id = Some("control-tab".into());
        let control = owned::ownership(&mine.home().path, "control", true, std::process::id())
            .claim(control)
            .unwrap();
        SessionStore::register(
            &app.services,
            &AgentSession::new(CONTROL).unwrap(),
            "control-tab",
            pid,
            &interactive_scope(&app),
        )
        .unwrap();
        let before = [row(&app, TARGET), row(&app, CONTROL)];
        Db::open(app.context.workspace())
            .unwrap()
            .with_ownership(Some(mine.clone()))
            .reap_dead_locks()
            .unwrap();
        assert_eq!([row(&app, TARGET), row(&app, CONTROL)], before);
        app.services
            .set_ownership_work_for_test(OwnershipWork::start(Some(mine.clone())));
        recovery::tick_until(&mut app, |app| app.services.ownership_recovered());
        recovery::tick_until(&mut app, |app| {
            !app.services.ownership_maintenance_pending_for_test()
        });
        assert_eq!(
            [row(&app, TARGET), row(&app, CONTROL)],
            before,
            "startup recovery and its worker reaper must preserve protected exact rows"
        );
        assert!(agent.is_running());
        Self {
            temporary,
            app,
            mine,
            agent: Some(agent),
            clock,
            kind,
            target: before[0].clone(),
            control: before[1].clone(),
            _leases: vec![lease, control],
        }
    }

    pub(super) fn assert_control(&self) {
        assert_eq!(
            row(&self.app, CONTROL),
            self.control,
            "other TUI's exact lock changed"
        );
    }

    pub(super) fn start_switching_tab(
        &mut self,
        recording: &TransportRecording,
    ) -> crate::tui::model::BrainTab {
        self.app
            .brain
            .replace_manual_transport(recording.transport());
        self.app.start_manual_session(name("Switching"));
        // The initial title update schedules maintenance early. Let it finish
        // while the old guard is still running, before refusal can stop it.
        self.app.tick_ownership();
        recovery::tick_until(&mut self.app, |app| {
            !app.services.ownership_maintenance_pending_for_test()
        });
        assert!(!self.mine.has_deferred_updates());
        self.app.effective_brain_tab().unwrap()
    }

    pub(super) fn assert_freed(&self) {
        let mut target = self.target.clone();
        target.6 = None;
        assert_eq!(
            row(&self.app, TARGET),
            target,
            "cleared conversation kept a stale lock"
        );
        self.assert_control();
    }

    pub(super) fn reopen_saved(&mut self) {
        let (dir, _claude) = self.history(TARGET);
        let _codex = (self.kind == AgentKind::Codex)
            .then(|| crate::agent::override_codex_sessions_dir_for_test(&dir));
        let _pi = (self.kind == AgentKind::Pi)
            .then(|| crate::agent::override_pi_sessions_dir_for_test(&dir));
        let recording = TransportRecording::default();
        self.app
            .brain
            .replace_brain_transport(recording.transport());
        assert!(
            self.app.open_or_focus_brain(None),
            "{:?}",
            self.app.status.error()
        );
        assert!(
            self.app.status.error().is_none(),
            "{:?}: {:?}",
            self.kind,
            self.app.status.error()
        );
        assert_eq!(recording.launch_specs().len(), 1);
        assert!(recording.launch_specs()[0].command.contains(TARGET));
        assert_eq!(
            self.app
                .services
                .locked_session_for_instance("saved-main", &interactive_scope(&self.app)),
            Some(TARGET.into())
        );
        self.assert_control();
    }

    pub(super) fn history(&self, session: &str) -> (PathBuf, Option<ClaudeTranscript>) {
        let claude = (self.kind == AgentKind::Claude)
            .then(|| ClaudeTranscript::create(self.app.context.workspace().root(), session));
        let dir = self.temporary.path().join("native-history");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("rollout-2026-12-29T00-00-00-{session}.jsonl")),
            "{}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join(crate::agent::pi_session_file_name(
                "2026-12-29T00-00-00-000Z",
                session,
            )),
            "{\"type\":\"session\"}\n",
        )
        .unwrap();
        (dir, claude)
    }
}

fn row(app: &App, native: &str) -> LockRow {
    let db = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    db.query_row(
        "SELECT agent_kind, agent_session_id, brain_instance_id, workspace_id,
        actor_id, channel, locked_pid FROM brain_sessions WHERE agent_session_id = ?1",
        [native],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ))
        },
    )
    .unwrap()
}
