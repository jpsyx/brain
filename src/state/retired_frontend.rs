//! Set aside the rows of a frontend Brain no longer runs, and bring them back.
//!
//! The `agent_kind` contracts list only registered frontends, so a database
//! that still holds OpenCode rows would fail or silently lose them when its
//! tables are rebuilt. Opening the database first moves those rows into one
//! archive table; a downgrade widens the contracts and moves them back.

use anyhow::Result;
use rusqlite::Connection;

use super::frontend_contract;
use super::manual_session::schema as manual_sessions;
use super::receiver::schema as receiver;
use crate::agent::retired::OPENCODE_KIND;

const ARCHIVE_TABLE: &str = "retired_frontend_rows";
const SESSIONS: &str = "brain_sessions";
const CONVERSATIONS: &str = "receiver_conversations";

/// The `agent_kind` contract of the last Brain that ran OpenCode, in its order.
const OPENCODE_ERA_AGENT_KINDS: &str = "'claude', 'codex', 'opencode', 'pi'";

/// Tables whose rows belong to exactly one frontend. A saved panel session
/// references its native session, so it is listed first and restored last.
const OWNED_TABLES: [&str; 4] = [
    manual_sessions::TABLE,
    receiver::REGISTRATION_TABLE,
    receiver::answer_cleanup_table(),
    SESSIONS,
];

/// Archive every OpenCode row before the contracts are narrowed.
///
/// A receiver conversation outlives its frontend: it keeps its transcript and
/// loses only the session binding, so its next message starts a new session.
pub(super) fn retire(connection: &Connection, version: i32) -> Result<()> {
    if version > manual_sessions::VERSION || !may_hold_opencode_rows(connection, version)? {
        return Ok(());
    }
    let transaction =
        rusqlite::Transaction::new_unchecked(connection, rusqlite::TransactionBehavior::Immediate)?;
    for table in OWNED_TABLES {
        let columns = columns_of(&transaction, table)?;
        if archive(&transaction, table, &columns)? {
            transaction.execute(
                &format!("DELETE FROM {table} WHERE agent_kind = ?1"),
                [OPENCODE_KIND],
            )?;
        }
    }
    let binding = ["conversation_id", "agent_kind", "agent_session_id"].map(str::to_owned);
    if !columns_of(&transaction, CONVERSATIONS)?.is_empty()
        && archive(&transaction, CONVERSATIONS, &binding)?
    {
        transaction.execute(
            &format!(
                "UPDATE {CONVERSATIONS} SET agent_kind = NULL, agent_session_id = NULL
                 WHERE agent_kind = ?1"
            ),
            [OPENCODE_KIND],
        )?;
    }
    transaction.commit()?;
    Ok(())
}

/// Whether opening the database at `path` would have OpenCode rows to retire.
///
/// Changes no file, so a database that is already current stays as it is. An
/// ordinary read-only connection would leave empty `-wal` and `-shm` files
/// beside a cleanly closed database, so one is used only when a write-ahead log
/// is waiting to be read. A database that cannot be read counts as a maybe: the
/// ordinary open then reports what is wrong with it.
pub(crate) fn needs_retiring(path: &std::path::Path) -> bool {
    let probe = || -> Result<bool> {
        let log = path.with_extension("db-wal");
        let pending_log = std::fs::metadata(log).is_ok_and(|metadata| metadata.len() > 0);
        let source = if pending_log {
            path.to_path_buf()
        } else {
            crate::sqlite_snapshot::immutable_uri(path).into()
        };
        let connection = Connection::open_with_flags(
            source,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
                | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )?;
        let version = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        Ok(version <= manual_sessions::VERSION && may_hold_opencode_rows(&connection, version)?)
    };
    probe().unwrap_or(true)
}

/// Give a database back the contracts and rows it had before OpenCode left.
///
/// Work recorded since the upgrade wins: a row whose identity is taken again,
/// or a conversation bound to another frontend, stays as it is.
pub(crate) fn restore_path(path: &std::path::Path) -> Result<()> {
    frontend_contract::rebuild_path(path, OPENCODE_ERA_AGENT_KINDS, |transaction| {
        if columns_of(transaction, ARCHIVE_TABLE)?.is_empty() {
            return Ok(());
        }
        for table in OWNED_TABLES.iter().rev() {
            restore_rows(transaction, table)?;
        }
        if !columns_of(transaction, CONVERSATIONS)?.is_empty() {
            transaction.execute_batch(&format!(
                "UPDATE {CONVERSATIONS}
                 SET agent_kind = json_extract(archived.row_json, '$.agent_kind'),
                     agent_session_id = json_extract(archived.row_json, '$.agent_session_id')
                 FROM {ARCHIVE_TABLE} AS archived
                 WHERE archived.source_table = '{CONVERSATIONS}'
                   AND {CONVERSATIONS}.conversation_id =
                       json_extract(archived.row_json, '$.conversation_id')
                   AND {CONVERSATIONS}.agent_kind IS NULL;"
            ))?;
        }
        transaction.execute_batch(&format!("DROP TABLE {ARCHIVE_TABLE};"))?;
        Ok(())
    })
}

/// Whether this database can still hold OpenCode rows.
///
/// Once the contracts are current no row can name OpenCode, and this one schema
/// read is all an ordinary open costs. Looking at the rows instead would read
/// past every stored receiver transcript.
fn may_hold_opencode_rows(connection: &Connection, version: i32) -> Result<bool> {
    if version < manual_sessions::VERSION {
        return Ok(true);
    }
    Ok(connection.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM sqlite_master
           WHERE type = 'table' AND instr(sql, ?1) > 0
             AND name IN (?2, ?3, ?4)
         )",
        rusqlite::params![
            format!("'{OPENCODE_KIND}'"),
            manual_sessions::TABLE,
            receiver::REGISTRATION_TABLE,
            receiver::answer_cleanup_table(),
        ],
        |row| row.get(0),
    )?)
}

/// Copy the OpenCode rows of `table` into the archive, creating it on demand.
/// Returns whether there were any.
fn archive(connection: &Connection, table: &str, columns: &[String]) -> Result<bool> {
    if !columns.iter().any(|column| column == "agent_kind") {
        return Ok(false);
    }
    let found: bool = connection.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE agent_kind = ?1)"),
        [OPENCODE_KIND],
        |row| row.get(0),
    )?;
    if !found {
        return Ok(false);
    }
    let fields = columns
        .iter()
        .map(|column| format!("'{column}', \"{column}\""))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {ARCHIVE_TABLE} (
           source_table TEXT NOT NULL,
           row_json     TEXT NOT NULL,
           PRIMARY KEY (source_table, row_json)
         );"
    ))?;
    connection.execute(
        &format!(
            "INSERT OR IGNORE INTO {ARCHIVE_TABLE} (source_table, row_json)
             SELECT '{table}', json_object({fields}) FROM {table}
             WHERE agent_kind = ?1 ORDER BY rowid"
        ),
        [OPENCODE_KIND],
    )?;
    Ok(true)
}

fn restore_rows(connection: &Connection, table: &str) -> Result<()> {
    let columns = columns_of(connection, table)?;
    if columns.is_empty() {
        return Ok(());
    }
    let names = columns
        .iter()
        .map(|column| format!("\"{column}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let values = columns
        .iter()
        .map(|column| format!("json_extract(row_json, '$.{column}')"))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "INSERT OR IGNORE INTO {table} ({names})
           SELECT {values} FROM {ARCHIVE_TABLE}
           WHERE source_table = '{table}' ORDER BY rowid;"
    ))?;
    Ok(())
}

/// The column names of `table`, empty when the table does not exist.
fn columns_of(connection: &Connection, table: &str) -> Result<Vec<String>> {
    Ok(connection
        .prepare("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests;
