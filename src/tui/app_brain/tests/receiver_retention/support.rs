use super::super::receiver_durable_support::{ReceiverClock, accept_email_job, accept_sms_job};
use super::super::*;

use crate::server::receiver::Channel;
use crate::state::{
    ReceiverAcceptance, ReceiverConversationId, ReceiverJobId, ReceiverSessionBinding,
};

pub(super) fn actor_for(channel: Channel) -> crate::actor::ActorContext {
    match channel {
        Channel::Email => email_actor(),
        Channel::Sms => sms_actor(),
    }
}

pub(super) fn setup_receiver_app(temporary: &tempfile::TempDir) -> (App, ReceiverClock, Db) {
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let db = Db::open(app.context.workspace()).expect("state DB");
    (app, clock, db)
}

pub(super) fn restarted_receiver_app(temporary: &tempfile::TempDir, clock: &ReceiverClock) -> App {
    let cli = Cli::parse_from(["tasks"]);
    let mut restarted = test_app(temporary, &cli, AgentKind::Claude);
    restarted.receiver.record_intent(true);
    restarted
        .services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    restarted
}

pub(super) fn accept_channel_job(
    app: &App,
    db: &Db,
    channel: Channel,
    prompt: &str,
    received_at_unix_ms: u64,
) -> ReceiverAcceptance {
    match channel {
        Channel::Email => accept_email_job(app, db, prompt, received_at_unix_ms),
        Channel::Sms => accept_sms_job(app, db, prompt, received_at_unix_ms),
    }
}

pub(super) fn count_registrations(state_db_path: &Path) -> i64 {
    rusqlite::Connection::open(state_db_path)
        .expect("open db")
        .query_row(
            "SELECT COUNT(*) FROM receiver_session_registrations",
            [],
            |row| row.get(0),
        )
        .expect("count registrations")
}

pub(super) fn count_ready_notices(state_db_path: &Path, job_id: ReceiverJobId) -> i64 {
    rusqlite::Connection::open(state_db_path)
        .expect("open db")
        .query_row(
            "SELECT COUNT(*) FROM receiver_deliveries
             WHERE job_id = ?1 AND response_kind = 'unavailable-notice' AND state = 'ready'",
            [job_id.to_string()],
            |row| row.get(0),
        )
        .expect("count ready notices")
}

pub(super) fn active_registration(state_db_path: &Path) -> (String, String) {
    rusqlite::Connection::open(state_db_path)
        .expect("open db")
        .query_row(
            "SELECT brain_instance_id, registered_session_id
             FROM receiver_session_registrations LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("load active registration")
}

pub(super) fn mark_all_locked_pids_dead(state_db_path: &Path) {
    rusqlite::Connection::open(state_db_path)
        .expect("open db")
        .execute(
            "UPDATE brain_sessions SET locked_pid = 999999 WHERE locked_pid IS NOT NULL",
            [],
        )
        .expect("mark dead pid");
}

/// Simulate `agent_session_start_hook.py` rotating placeholder `P` to native session `N != P`
/// with the given `source` and `pid`, clearing `P.locked_pid = NULL`.
pub(super) fn rotate_session_p_to_n(
    state_db_path: &Path,
    workspace_id: WorkspaceId,
    instance: &str,
    placeholder_p: &str,
    native_n: &str,
    source: Option<&str>,
    pid: i32,
) {
    let conn = rusqlite::Connection::open(state_db_path).expect("open db");
    let (agent_kind, actor_id, channel): (String, String, String) = conn
        .query_row(
            "SELECT agent_kind, actor_id, channel FROM brain_sessions
             WHERE workspace_id = ?1 AND brain_instance_id = ?2 AND agent_session_id = ?3",
            rusqlite::params![workspace_id.to_string(), instance, placeholder_p],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("load placeholder row");
    conn.execute(
        "INSERT INTO brain_sessions
           (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
            workspace_id, actor_id, channel, created_at, last_active_at, completion_status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 2000, 2000, 'active')",
        rusqlite::params![
            agent_kind,
            native_n,
            instance,
            pid,
            source,
            workspace_id.to_string(),
            actor_id,
            channel,
        ],
    )
    .expect("insert rotated session N");
    conn.execute(
        "UPDATE brain_sessions SET locked_pid = NULL
         WHERE workspace_id = ?1 AND brain_instance_id = ?2 AND agent_session_id = ?3",
        rusqlite::params![workspace_id.to_string(), instance, placeholder_p],
    )
    .expect("clear placeholder P locked_pid");
}

/// Seed a Claude transcript, released prior session, conversation binding, and due
/// `attempt_kind = 'recovery'` job state for `job_id`.
pub(super) fn seed_due_recovery_job(
    app: &App,
    db: &Db,
    clock: &ReceiverClock,
    channel: Channel,
    job_id: ReceiverJobId,
    conversation_id: ReceiverConversationId,
) -> ClaudeTranscript {
    let session = AgentSession::new(uuid::Uuid::new_v4().to_string()).expect("recovery session");
    let transcript = ClaudeTranscript::create(app.context.workspace().root(), session.as_str());
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        actor_for(channel),
    );
    SessionStore::register(db, &session, "prior-recovery-owner", 41, &scope)
        .expect("register prior session");
    rusqlite::Connection::open(app.context.state_db_path())
        .expect("conn")
        .execute(
            "UPDATE brain_sessions SET source = 'startup' WHERE agent_session_id = ?1",
            [session.as_str()],
        )
        .expect("mark source");
    SessionStore::release(db, "prior-recovery-owner").expect("release prior");
    let binding = ReceiverSessionBinding::new(AgentKind::Claude, session.as_str()).expect("bind");
    db.update_receiver_conversation(
        conversation_id,
        "portable transcript",
        Some(&binding),
        clock.unix_ms(),
    )
    .expect("bind conversation");
    rusqlite::Connection::open(app.context.state_db_path())
        .expect("conn")
        .execute(
            "UPDATE receiver_jobs
             SET state = 'retrying', attempt_kind = 'recovery', recovery_count = 1,
                 retry_at_unix_ms = ?1, retry_from_state = 'processing',
                 recovery_expires_at_unix_ms = ?2,
                 absolute_work_expires_at_unix_ms = ?3,
                 claim_owner = NULL, claim_expires_at_unix_ms = NULL,
                 observation_instance = NULL, observation_session_id = NULL,
                 observation_revision = 0
             WHERE workspace_id = ?4 AND job_id = ?5",
            rusqlite::params![
                clock.unix_ms(),
                clock.unix_ms() + 300_000,
                clock.unix_ms() + 1_800_000,
                app.context.workspace().id().to_string(),
                job_id.to_string(),
            ],
        )
        .expect("set due recovery");
    transcript
}
