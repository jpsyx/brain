use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{needs_retiring, restore_path};
use crate::state::Db;

const WORKSPACE: &str = "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b";

struct Fixture {
    _directory: tempfile::TempDir,
    path: PathBuf,
}

impl Fixture {
    /// A database exactly as the last OpenCode-era Brain leaves it.
    fn opencode_era() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state.db");
        open(&path);
        restore_path(&path).unwrap();
        Self {
            _directory: directory,
            path,
        }
    }

    fn execute(&self, sql: &str) {
        let connection = Connection::open(&self.path).unwrap();
        connection.execute_batch(sql).unwrap();
    }

    fn text(&self, sql: &str) -> Vec<String> {
        Connection::open(&self.path)
            .unwrap()
            .prepare(sql)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn seed_conversation(&self, id: &str) {
        self.execute(&format!(
            "INSERT INTO receiver_conversations
               (conversation_id, workspace_id, user_id, channel, conversation_key,
                transcript_markdown, agent_kind, agent_session_id,
                created_at_unix_ms, updated_at_unix_ms)
             VALUES ('{id}', '{WORKSPACE}', 'pablo', 'email', '{id}', 'kept',
                     'opencode', 'oc-{id}', 1, 2);"
        ));
    }
}

fn open(path: &Path) -> Db {
    Db::open_path_with_legacy_identity(path, WORKSPACE, "pablo").unwrap()
}

const CONTRACTS: &str = "SELECT name FROM sqlite_master
    WHERE type = 'table' AND instr(sql, '''opencode''') > 0 ORDER BY name";
const CLEANUPS: &str = "SELECT json_array(job_id, agent_kind, registered_session_id,
    session_released, updated_at_unix_ms) FROM receiver_answer_cleanups";

#[test]
fn an_open_answer_cleanup_never_blocks_the_narrower_contract() {
    let fixture = Fixture::opencode_era();
    fixture.seed_conversation("one");
    fixture.execute(&format!(
        "PRAGMA foreign_keys = OFF;
         INSERT INTO receiver_answer_cleanups
           (job_id, job_token, workspace_id, conversation_id, brain_instance_id, agent_kind,
            actor_id, channel, registered_session_id, actual_session_id,
            created_at_unix_ms, updated_at_unix_ms)
         VALUES ('job', 'token', '{WORKSPACE}', 'one', 'instance', 'opencode',
                 'pablo', 'email', 'oc-one', 'oc-one', 3, 4);"
    ));
    let before = fixture.text(CLEANUPS);

    open(&fixture.path);

    assert!(fixture.text(CLEANUPS).is_empty());
    assert!(fixture.text(CONTRACTS).is_empty());

    restore_path(&fixture.path).unwrap();

    assert_eq!(fixture.text(CLEANUPS), before);
    assert_eq!(
        fixture.text(CONTRACTS),
        [
            "manual_sessions",
            "receiver_answer_cleanups",
            "receiver_session_registrations"
        ]
    );
}

#[test]
fn a_conversation_answered_by_another_frontend_since_keeps_that_binding() {
    let fixture = Fixture::opencode_era();
    fixture.seed_conversation("moved");
    fixture.seed_conversation("untouched");
    open(&fixture.path);
    fixture.execute(
        "UPDATE receiver_conversations
         SET agent_kind = 'claude', agent_session_id = 'claude-native'
         WHERE conversation_id = 'moved';",
    );

    restore_path(&fixture.path).unwrap();

    assert_eq!(
        fixture.text(
            "SELECT conversation_id || ':' || agent_kind || ':' || agent_session_id
             FROM receiver_conversations ORDER BY conversation_id"
        ),
        [
            "moved:claude:claude-native",
            "untouched:opencode:oc-untouched"
        ]
    );
}

#[test]
fn a_database_without_opencode_rows_gets_no_archive_table() {
    let fixture = Fixture::opencode_era();

    open(&fixture.path);

    assert!(
        fixture
            .text("SELECT name FROM sqlite_master WHERE name = 'retired_frontend_rows'")
            .is_empty()
    );
    assert!(fixture.text(CONTRACTS).is_empty());
}

#[test]
fn restoring_a_missing_database_creates_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("state.db");

    restore_path(&path).unwrap();

    assert!(!path.exists());
}

#[test]
fn asking_whether_rows_must_be_retired_changes_no_file() {
    let fixture = Fixture::opencode_era();
    let files = || {
        std::fs::read_dir(fixture.path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| (entry.file_name(), std::fs::read(entry.path()).unwrap()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };

    let before = files();
    assert!(needs_retiring(&fixture.path));
    assert_eq!(files(), before);

    open(&fixture.path);
    let before = files();
    assert!(!needs_retiring(&fixture.path));
    assert_eq!(files(), before);
}

#[test]
fn a_contract_still_in_the_write_ahead_log_is_seen() {
    let fixture = Fixture::opencode_era();
    let _open = open(&fixture.path);
    assert!(!needs_retiring(&fixture.path));

    let older = Connection::open(&fixture.path).unwrap();
    older
        .execute_batch(
            "PRAGMA wal_autocheckpoint = 0; PRAGMA writable_schema = ON;
             UPDATE sqlite_master SET sql = replace(sql, '''pi''', '''opencode'', ''pi''')
             WHERE name = 'manual_sessions';",
        )
        .unwrap();

    assert!(needs_retiring(&fixture.path));
}
